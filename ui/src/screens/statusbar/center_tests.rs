//! A long title in the center slot is cut and leaves the side slots their
//! room, as in the default bottom bar: progress bar, chapter title, battery
//! and page.

use alloc::{string::ToString, vec, vec::Vec};

use super::*;
use crate::statusbar::{Bar, MaxWidth, Piece, Slot, Thickness};

const LEFT: i32 = 40;
/// The reader's bar at the default margins.
const WIDTH: u32 = 604;

/// Every pixel drawn, text and shapes alike.
struct Ink(Vec<Point>);

impl OriginDimensions for Ink {
    fn size(&self) -> Size {
        Size::new(1000, 1000)
    }
}

impl DrawTarget for Ink {
    type Color = Gray4;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        self.0.extend(pixels.into_iter().map(|Pixel(at, _)| at));
        Ok(())
    }
}

fn text(s: &str) -> Slot {
    Slot(vec![Piece::Text(s.to_string())])
}

fn default_bottom(title: &str) -> Bar {
    let bar = Piece::CappedProgress { fraction: 0.5, thickness: Thickness::Normal, track: true, max_width: MaxWidth::Percent60 };
    let right = vec![Piece::BatteryIcon { percent: 80, charging: false }, Piece::Text(" \u{b7} 12/30".to_string())];
    Bar { left: Slot(vec![bar]), center: text(title), right: Slot(right), text_size: TextSize::Medium, separators: false }
}

/// The columns with ink in `from..to`, first and last.
fn columns(bar: &Bar, from: i32, to: i32) -> Option<(i32, i32)> {
    let mut t = Ink(Vec::new());
    let Ok(()) = draw_bar(&mut t, bar, LEFT, WIDTH, 20);
    let xs = || t.0.iter().map(|at| at.x).filter(|x| (from..to).contains(x));
    Some((xs().min()?, xs().max()?))
}

const LONG: &str = "Chapter 7: In Which Our Hero Meets a Stranger and Learns the Truth of His Birth";

#[test]
fn a_long_center_title_leaves_the_sides_their_room() {
    let right = LEFT + WIDTH as i32;
    let page = |title| columns(&default_bottom(title), right - 110, right);
    assert_eq!(page(LONG), page("Chapter 7"), "the battery and the page number stay whole");
    let (start, end) = columns(&default_bottom(LONG), 0, LEFT + 100).expect("a progress bar");
    assert_eq!(start, LEFT);
    assert!(end - start + 1 >= 72, "the progress bar is {} px", end - start + 1);
}

#[test]
fn a_long_center_title_stays_inside_the_bar() {
    let (start, end) = columns(&default_bottom(LONG), i32::MIN, i32::MAX).expect("ink");
    assert!(start >= LEFT && end < LEFT + WIDTH as i32, "ink in {start}..={end}");
}

#[test]
fn a_long_side_title_does_not_cut_a_short_center() {
    let font = bar_font(TextSize::Medium);
    let bar = Bar { left: text(LONG), center: text("12/30"), right: text("38%"), text_size: TextSize::Medium, separators: false };
    assert_eq!(center_width(font, &bar, WIDTH as i32), font.width("12/30"));
}
