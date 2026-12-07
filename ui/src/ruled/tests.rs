//! What "done" means for exercise 2. Claude's file: these tests define the
//! behavior. They are `#[ignore]`d so the workspace stays green; run them with
//! `cargo test -p kinda-ui ruled -- --ignored` and remove each `#[ignore]`
//! once its test passes.
//!
//! Every test draws on a small canvas and checks pixels. A rule for a line
//! with baseline `b` covers rows `b + GAP` to `b + GAP + thickness - 1`, and
//! columns `left` to `right - 1`.

extern crate std;

use std::{format, vec, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::*;

const W: u32 = 140;
const H: u32 = 260;

/// A gray canvas that records what was drawn; `None` is untouched.
struct Canvas(Vec<Option<Gray4>>);

impl Canvas {
    fn new() -> Self {
        Self(vec![None; (W * H) as usize])
    }

    fn at(&self, x: i32, y: i32) -> Option<Gray4> {
        self.0[(y as u32 * W + x as u32) as usize]
    }

    /// The rows that have any drawn pixel.
    fn rows(&self) -> Vec<i32> {
        (0..H as i32).filter(|&y| (0..W as i32).any(|x| self.at(x, y).is_some())).collect()
    }

    /// Which columns of row `y` are drawn, as a string of '#' and '.' from
    /// column `from` to `to - 1`.
    fn pattern(&self, y: i32, from: i32, to: i32) -> std::string::String {
        (from..to).map(|x| if self.at(x, y).is_some() { '#' } else { '.' }).collect()
    }
}

impl OriginDimensions for Canvas {
    fn size(&self) -> Size {
        Size::new(W, H)
    }
}

impl DrawTarget for Canvas {
    type Color = Gray4;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, c) in pixels {
            if p.x >= 0 && p.y >= 0 && (p.x as u32) < W && (p.y as u32) < H {
                self.0[(p.y as u32 * W + p.x as u32) as usize] = Some(c);
            }
        }
        Ok(())
    }
}

const AREA: Rectangle = Rectangle::new(Point::new(10, 0), Size::new(120, 250));

fn line(baseline: i32) -> LineBox {
    LineBox { baseline, left: 10, right: 130, height: 48 }
}

fn settings(style: Style, thickness: u8) -> Settings {
    Settings { on: true, style, thickness, darkness: Darkness::Black, to_bottom: false }
}

fn draw_lines(lines: &[LineBox], s: &Settings) -> Canvas {
    let mut canvas = Canvas::new();
    let Ok(()) = draw(lines.iter().copied(), s, AREA, &mut canvas);
    canvas
}

#[test]
#[ignore = "exercise 2"]
fn solid_rules_sit_under_each_line() {
    let c = draw_lines(&[line(40), line(88)], &settings(Style::Solid, 2));
    assert_eq!(c.rows(), [45, 46, 93, 94]);
    for y in [45, 46, 93, 94] {
        assert_eq!(c.pattern(y, 0, W as i32), format!("{}{}{}", ".".repeat(10), "#".repeat(120), ".".repeat(10)));
    }
    assert_eq!(c.at(10, 45), Some(Gray4::BLACK));
}

#[test]
#[ignore = "exercise 2"]
fn thickness_is_one_to_three_rows() {
    for t in 1..=3u8 {
        let c = draw_lines(&[line(40)], &settings(Style::Solid, t));
        let expected: Vec<i32> = (45..45 + i32::from(t)).collect();
        assert_eq!(c.rows(), expected, "thickness {t}");
    }
}

#[test]
#[ignore = "exercise 2"]
fn dashes_repeat_from_the_left_edge() {
    let c = draw_lines(&[line(40)], &settings(Style::Dashed, 2));
    // 10 on, 6 off, from x = 10; the last dash is cut at the right edge.
    let one = format!("{}{}", "#".repeat(DASH_ON as usize), ".".repeat(DASH_OFF as usize));
    let expected: std::string::String = one.repeat(8).chars().take(120).collect();
    assert_eq!(c.pattern(45, 10, 130), expected);
    assert_eq!(c.pattern(46, 10, 130), expected, "every row of a thick dash");
    assert_eq!(c.pattern(45, 0, 10), "..........");
}

#[test]
#[ignore = "exercise 2"]
fn dots_are_squares_with_twice_their_size_between() {
    let c = draw_lines(&[line(40)], &settings(Style::Dotted, 2));
    let expected: std::string::String = "##....".repeat(20);
    assert_eq!(c.pattern(45, 10, 130), expected);
    assert_eq!(c.pattern(46, 10, 130), expected);
    assert_eq!(c.rows(), [45, 46]);
    let thin = draw_lines(&[line(40)], &settings(Style::Dotted, 1));
    assert_eq!(thin.pattern(45, 10, 22), "#..#..#..#..");
}

#[test]
#[ignore = "exercise 2"]
fn gray_rules_use_the_gray() {
    let s = Settings { darkness: Darkness::Gray(9), ..settings(Style::Solid, 1) };
    let c = draw_lines(&[line(40)], &s);
    assert_eq!(c.at(50, 45), Some(Gray4::new(9)));
}

#[test]
#[ignore = "exercise 2"]
fn rules_continue_to_the_bottom_when_asked() {
    let s = Settings { to_bottom: true, ..settings(Style::Solid, 2) };
    // Text lines narrower than the area, to tell their edges from the area's.
    let narrow = |baseline| LineBox { left: 20, right: 120, ..line(baseline) };
    let c = draw_lines(&[narrow(40), narrow(88)], &s);
    // Then every 48 px (the last line's height) while the rule fits in the
    // area (rows 0 to 249): baselines 136, 184 and 232.
    assert_eq!(c.rows(), [45, 46, 93, 94, 141, 142, 189, 190, 237, 238]);
    // Text lines keep their own edges; continued rules span the text area.
    assert_eq!(c.pattern(93, 0, W as i32), format!("{}{}{}", ".".repeat(20), "#".repeat(100), ".".repeat(20)));
    assert_eq!(c.pattern(237, 0, W as i32), format!("{}{}{}", ".".repeat(10), "#".repeat(120), ".".repeat(10)));
}

#[test]
#[ignore = "exercise 2"]
fn a_rule_that_would_leave_the_area_is_not_drawn() {
    let s = settings(Style::Solid, 3);
    // Baseline 244: its rule would cover rows 249 to 251, past the area.
    let c = draw_lines(&[line(196), line(244)], &s);
    assert_eq!(c.rows(), [201, 202, 203]);
}

#[test]
#[ignore = "exercise 2"]
fn a_page_without_text_lines_gets_no_rules() {
    let s = Settings { to_bottom: true, ..settings(Style::Solid, 2) };
    assert!(draw_lines(&[], &s).rows().is_empty());
}

#[test]
#[ignore = "exercise 2"]
fn lines_keep_their_own_edges() {
    // A quote is narrower: its rule follows its line box.
    let quote = LineBox { left: 40, right: 100, ..line(40) };
    let c = draw_lines(&[quote], &settings(Style::Solid, 1));
    assert_eq!(c.pattern(45, 0, W as i32), format!("{}{}{}", ".".repeat(40), "#".repeat(60), ".".repeat(40)));
}
