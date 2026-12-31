//! Host tests for the bake-time glyph code `build.rs` uses (`build/glyphs.rs`).

extern crate alloc;

#[path = "../build/glyphs.rs"]
mod glyphs;

use glyphs::{Hint, ink_level, kern_pairs, pack_nibbles, pair_key, rasterize};
use skrifa::{FontRef, MetadataProvider};

const INTER: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");

fn glyph_id(font: &FontRef<'_>, c: char) -> u16 {
    u16::try_from(font.charmap().map(c).expect("glyph").to_u32()).expect("glyph id fits")
}

#[test]
fn ink_level_is_the_coverage_in_16_steps() {
    assert_eq!([0, 8, 9, 128, 246, 247, 255].map(ink_level), [0, 0, 1, 8, 14, 15, 15]);
    assert!((0..255u8).all(|cov| ink_level(cov) <= ink_level(cov + 1)));
}

#[test]
fn weight_grows_strokes_up_from_the_baseline() {
    let font = FontRef::new(INTER).expect("Inter");
    let l = glyph_id(&font, 'l');
    let hint = glyphs::hinter(&font, 30.0, Hint::Light).expect("Inter hints");
    let draw = |weight| rasterize(&font, l, 30.0, hint.as_ref(), 0.0, weight).expect("an l draws").expect("an l has an outline");
    let (plain, heavy) = (draw(0.0), draw(1.0));
    // A pixel wider and a pixel higher, on the same baseline.
    assert_eq!(heavy.top, plain.top + 1);
    assert_eq!(heavy.top - i32::try_from(heavy.height).expect("fits"), plain.top - i32::try_from(plain.height).expect("fits"));
    let ink = |g: &glyphs::Glyph| g.levels.iter().map(|&v| f32::from(v)).sum::<f32>() / 15.0;
    let row = ink(&heavy) / heavy.height as f32 - ink(&plain) / plain.height as f32;
    assert!((row - 1.0).abs() < 0.1, "each row got {row} px more ink");
}

#[test]
fn nibbles_pack_rows_to_whole_bytes() {
    // Two rows of three: each row takes two bytes, the last low nibble is 0.
    assert_eq!(pack_nibbles(&[1, 2, 3, 4, 5, 6], 3), [0x12, 0x30, 0x45, 0x60]);
    assert_eq!(pack_nibbles(&[15, 0], 2), [0xF0]);
    assert!(pack_nibbles(&[], 0).is_empty());
}

#[test]
fn pair_keys_cover_printable_ascii_only() {
    assert_eq!(pair_key(' ', ' '), Some(0));
    assert_eq!(pair_key('~', '~'), Some(94 * 95 + 94));
    assert_eq!(pair_key('é', 'a'), None);
    assert_eq!(pair_key('a', '\n'), None);
}

#[test]
fn rasterized_glyphs_have_ink_and_a_blank_space() {
    let font = FontRef::new(INTER).expect("Inter");
    let l = glyph_id(&font, 'l');
    for hint in [Hint::Off, Hint::Light, Hint::Full] {
        let instance = glyphs::hinter(&font, 30.0, hint).expect("Inter hints");
        assert_eq!(instance.is_none(), hint == Hint::Off);
        let g = rasterize(&font, l, 30.0, instance.as_ref(), 0.0, 0.5).expect("an l draws").expect("an l has an outline");
        assert_eq!(g.levels.len(), g.width * g.height);
        // A letter l is a tall thin stem: taller than wide, with full-ink pixels.
        assert!(g.height > 3 * g.width, "{hint:?}: {}x{}", g.width, g.height);
        assert!(g.levels.contains(&15), "{hint:?}: a stem has a solid core");
        // Trimmed: every edge row and column holds ink.
        assert!(g.levels[..g.width].iter().any(|&v| v != 0) && g.levels[g.levels.len() - g.width..].iter().any(|&v| v != 0));
    }
    assert_eq!(rasterize(&font, glyph_id(&font, ' '), 30.0, None, 0.0, 0.5), Ok(None));
}

#[test]
fn a_failed_step_is_an_error_that_names_it() {
    let font = FontRef::new(INTER).expect("Inter");
    // A glyph id past the font's last: no outline, not a blank glyph.
    let error = rasterize(&font, u16::MAX, 30.0, None, 0.0, 0.5).expect_err("no such glyph");
    assert!(error.contains("65535") && error.contains("no outline"), "{error}");
    // Bytes that aren't a font: no silent empty kerning table.
    for garbage in [&b""[..], &b"not a font"[..], &INTER[..64]] {
        let error = kern_pairs(garbage, 30.0).expect_err("not a font");
        assert!(error.contains("kerning"), "{error}");
    }
}

#[test]
fn a_sub_pixel_shift_moves_the_ink_right() {
    let font = FontRef::new(INTER).expect("Inter");
    let l = glyph_id(&font, 'l');
    let centre = |x_offset: f32| {
        let g = rasterize(&font, l, 30.0, None, x_offset, 0.0).expect("an l draws").expect("an l has an outline");
        let (mut sum, mut ink) = (0.0f32, 0.0f32);
        for (i, &v) in g.levels.iter().enumerate() {
            sum += (g.left as f32 + (i % g.width) as f32) * f32::from(v);
            ink += f32::from(v);
        }
        sum / ink
    };
    let shift = centre(0.5) - centre(0.0);
    assert!((shift - 0.5).abs() < 0.1, "moved {shift} px for a half pixel");
}

#[test]
fn kerning_pulls_av_together_and_leaves_plain_pairs_alone() {
    let pairs = kern_pairs(INTER, 30.0).expect("Inter shapes");
    assert!(pairs.windows(2).all(|w| w[0].0 < w[1].0), "sorted by key");
    let delta = |a, b| pair_key(a, b).and_then(|k| pairs.binary_search_by_key(&k, |&(k, _)| k).ok()).map_or(0, |i| pairs[i].1);
    assert!(delta('A', 'V') < -8, "AV kerned by {} /16 px", delta('A', 'V'));
    assert_eq!(delta('l', 'l'), 0);
    // A bigger size scales the same pair up.
    let big = kern_pairs(INTER, 38.0).expect("Inter shapes");
    let key = pair_key('A', 'V').expect("ascii");
    let at = |p: &[(u16, i8)]| p.iter().find(|&&(k, _)| k == key).map(|&(_, d)| d).expect("AV is kerned");
    assert!(at(&big) < at(&pairs));
}

#[test]
fn kerning_holds_no_substitution_effects() {
    // Inter's contextual alternates and arrow ligatures ("->", "<=") change
    // glyphs, not spacing: shaping with only `kern` leaves them out.
    let pairs = kern_pairs(INTER, 30.0).expect("Inter shapes");
    for (a, b) in [('-', '>'), ('<', '='), ('<', '-'), ('=', '>')] {
        let key = pair_key(a, b).expect("ascii");
        let delta = pairs.binary_search_by_key(&key, |&(k, _)| k).map_or(0, |i| pairs[i].1);
        assert!(delta.abs() <= 32, "{a}{b} moved {delta} /16 px");
    }
    assert!(pairs.iter().all(|&(_, d)| d.abs() < 100), "no pair moves a letter by 6 px");
}
