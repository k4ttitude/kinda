//! What `tests.rs` doesn't cover: odd line boxes, saved settings out of
//! range, and rules together with a page's text.

extern crate std;

use std::{vec, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::*;

const SIDE: u32 = 64;
const AREA: Rectangle = Rectangle::new(Point::zero(), Size::new(SIDE, SIDE));

/// A gray page, white where nothing was drawn. Counts the fills.
struct Sheet {
    luma: Vec<u8>,
    fills: u32,
}

impl Sheet {
    fn new() -> Self {
        Self { luma: vec![15; (SIDE * SIDE) as usize], fills: 0 }
    }

    fn at(&self, x: i32, y: i32) -> u8 {
        self.luma[(y * SIDE as i32 + x) as usize]
    }

    fn inked_rows(&self) -> Vec<i32> {
        (0..SIDE as i32).filter(|&y| (0..SIDE as i32).any(|x| self.at(x, y) != 15)).collect()
    }
}

impl OriginDimensions for Sheet {
    fn size(&self) -> Size {
        AREA.size
    }
}

impl DrawTarget for Sheet {
    type Color = Gray4;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, c) in pixels {
            assert!(AREA.contains(p), "{p:?} is off the page");
            self.luma[(p.y * SIDE as i32 + p.x) as usize] = c.luma();
        }
        Ok(())
    }

    fn fill_solid(&mut self, area: &Rectangle, color: Gray4) -> Result<(), Self::Error> {
        self.fills += 1;
        self.draw_iter(area.points().map(|p| Pixel(p, color)))
    }
}

fn line(baseline: i32, height: i32) -> LineBox {
    LineBox { baseline, left: 0, right: SIDE as i32, height }
}

fn solid(darkness: Darkness) -> Settings {
    Settings { on: true, style: Style::Solid, thickness: 1, darkness, to_bottom: true }
}

fn drawn(lines: &[LineBox], settings: &Settings) -> Sheet {
    let mut sheet = Sheet::new();
    let Ok(()) = draw(lines.iter().copied(), settings, AREA, &mut sheet);
    sheet
}

#[test]
fn a_line_without_height_or_width_ends_the_rules() {
    let s = solid(Darkness::Black);
    assert_eq!(drawn(&[line(10, 0)], &s).inked_rows(), [10 + GAP]);
    assert_eq!(drawn(&[line(10, -8)], &s).inked_rows(), [10 + GAP]);
    for style in [Style::Solid, Style::Dashed, Style::Dotted] {
        let empty = LineBox { left: 20, right: 20, ..line(10, 48) };
        let s = Settings { style, to_bottom: false, ..s };
        assert_eq!(drawn(&[empty], &s).fills, 0, "{style:?}");
    }
}

#[test]
fn coordinates_at_the_ends_of_their_range_draw_nothing() {
    let s = solid(Darkness::Black);
    for baseline in [i32::MAX - 1, i32::MAX] {
        assert_eq!(drawn(&[line(baseline, i32::MAX)], &s).fills, 0, "{baseline}");
    }
    assert_eq!(drawn(&[line(i32::MIN, 48)], &s).fills, 0);
}

#[test]
fn a_rule_is_filled_not_drawn_pixel_by_pixel() {
    let s = Settings { to_bottom: false, ..solid(Darkness::Black) };
    assert_eq!(drawn(&[line(10, 48)], &s).fills, 1);
    // 64 px of 10 on, 6 off.
    assert_eq!(drawn(&[line(10, 48)], &Settings { style: Style::Dashed, ..s }).fills, 4);
}

#[test]
fn saved_settings_are_brought_into_range() {
    let odd = |thickness, darkness| Settings { thickness, darkness, ..Settings::default() }.clamped();
    assert_eq!((odd(0, Darkness::Black).thickness, odd(200, Darkness::Black).thickness), (1, 3));
    let grays = [0, 1, DARK, 8, 9, LIGHT, 14, 255].map(|level| odd(1, Darkness::Gray(level)).darkness);
    let (dark, light) = (Darkness::Gray(DARK), Darkness::Gray(LIGHT));
    assert_eq!(grays, [dark, dark, dark, dark, light, light, light, light]);
    let default = Settings::default();
    assert_eq!(default.clamped(), default);
    // Drawn without clamping first, a thickness still stays 1 to 3 rows.
    assert_eq!(drawn(&[line(10, 48)], &Settings { thickness: 200, to_bottom: false, ..solid(Darkness::Black) }).inked_rows(), [15, 16, 17]);
}

/// A letter whose tail crosses the rule under line 10: a black stem with a
/// gray edge right of it.
fn letter(sheet: &mut Sheet) -> Result<(), core::convert::Infallible> {
    sheet.fill_solid(&Rectangle::new(Point::new(30, 5), Size::new(2, 20)), Gray4::BLACK)?;
    sheet.fill_solid(&Rectangle::new(Point::new(32, 5), Size::new(1, 20)), Gray4::new(12))
}

fn page(settings: &Settings) -> Sheet {
    let mut sheet = Sheet::new();
    let Ok(()) = draw_with_text([line(10, 48)].into_iter(), settings, AREA, &mut sheet, letter);
    sheet
}

#[test]
fn a_letter_across_a_rule_leaves_both_whole() {
    let y = 10 + GAP;
    // A black rule isn't cut by the letter's gray edge.
    let black = page(&solid(Darkness::Black));
    assert!((0..SIDE as i32).all(|x| black.at(x, y) == 0));
    // A gray rule doesn't hide the letter's stem.
    let gray = page(&solid(Darkness::Gray(LIGHT)));
    assert_eq!([29, 30, 31, 32, 33].map(|x| gray.at(x, y)), [LIGHT, 0, 0, 12, LIGHT]);
}

#[test]
fn off_draws_only_the_text() {
    let off = page(&Settings { on: false, ..solid(Darkness::Black) });
    let mut text = Sheet::new();
    let Ok(()) = letter(&mut text);
    assert!(off.luma == text.luma);
}
