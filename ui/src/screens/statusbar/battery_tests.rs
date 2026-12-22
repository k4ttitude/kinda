//! The battery icon in a drawn slot: its charge level, and its height and
//! the progress bar's against the digits.

use alloc::{string::ToString, vec, vec::Vec};

use super::*;
use crate::statusbar::{Piece, Slot};

const BASELINE: i32 = 50;

/// Records the pixels drawn one by one, as text and icons are.
struct Pixels(Vec<(Point, u8)>);

impl OriginDimensions for Pixels {
    fn size(&self) -> Size {
        Size::new(1000, 1000)
    }
}

impl DrawTarget for Pixels {
    type Color = Gray4;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        self.0.extend(pixels.into_iter().map(|Pixel(at, color)| (at, color.luma())));
        Ok(())
    }
}

fn drawn(font: &Font, piece: Piece) -> Vec<(Point, u8)> {
    let mut t = Pixels(Vec::new());
    let Ok(()) = draw_slot(&mut t, font, &Slot(vec![piece]), 0, 200, BASELINE, Align::Left);
    t.0
}

fn battery(percent: u8, charging: bool) -> Piece {
    Piece::BatteryIcon { percent, charging }
}

/// Twice the middle of the rows with solid ink, so half pixels count.
fn twice_middle(pixels: &[(Point, u8)]) -> i32 {
    let rows = || pixels.iter().filter(|&&(_, luma)| luma < 8).map(|(at, _)| at.y);
    rows().min().expect("ink") + rows().max().expect("ink") + 1
}

#[test]
fn the_battery_loses_ink_as_it_drains() {
    let ink = |percent| drawn(&text::REGULAR_22, battery(percent, false)).len();
    for (more, less) in [(80, 60), (60, 40), (40, 20), (20, 5)] {
        assert!(ink(more) > ink(less), "{more}% against {less}%");
    }
    assert_ne!(drawn(&text::REGULAR_22, battery(80, true)), drawn(&text::REGULAR_22, battery(80, false)));
}

#[test]
fn the_battery_is_level_with_the_digits() {
    for size in [TextSize::Small, TextSize::Medium, TextSize::Large] {
        let font = bar_font(size);
        let digits = twice_middle(&drawn(font, Piece::Text("82".to_string())));
        let icon = twice_middle(&drawn(font, battery(80, false)));
        assert!((digits - icon).abs() <= 2, "{size:?}: digits at {digits}/2, icon at {icon}/2");
    }
}

#[test]
fn the_progress_bar_is_level_with_the_battery() {
    for size in [TextSize::Small, TextSize::Medium, TextSize::Large] {
        let font = bar_font(size);
        let icon = twice_middle(&drawn(font, battery(80, false)));
        for thickness in [Thickness::Thin, Thickness::Normal, Thickness::Thick] {
            let bar = twice_middle(&drawn(font, Piece::Progress { fraction: 1.0, thickness, track: false }));
            assert_eq!(bar, icon, "{size:?}, {thickness:?}");
        }
    }
}
