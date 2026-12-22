//! Drawing helpers shared by every screen: the design's grays, squircle
//! corners, dotted dividers, icons, and the black-and-white dither the panel
//! uses until it can show grays.

pub mod text;

use embedded_graphics::{
    pixelcolor::{Gray4, GrayColor},
    prelude::*,
    primitives::Rectangle,
};

mod assets {
    use super::text::{Font, Glyph};
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

pub use assets::{Icon, IconSize};

/// Black: text, lines, selected items (`--ink`).
pub const INK: Gray4 = Gray4::BLACK;
/// White: the paper (`--paper`).
pub const PAPER: Gray4 = Gray4::WHITE;
/// Light static chrome: header line, separators, outlines (`--stroke`, level 11).
pub const STROKE: Gray4 = Gray4::new(11);
/// Very light panel behind the heatmap (`--tint`, level 14).
pub const TINT: Gray4 = Gray4::new(14);

/// 4×4 ordered-dither thresholds.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Whether a pixel of `gray` at (`x`, `y`) is black on a black-and-white
/// panel. Black and white map to themselves; a gray inks the share of pixels
/// its darkness asks for, in a fixed 4×4 pattern.
#[inline]
pub fn dither_ink(gray: Gray4, x: i32, y: i32) -> bool {
    let luma = gray.luma();
    luma < 15 && luma <= BAYER[(y & 3) as usize][(x & 3) as usize]
}

/// Pixels left out at each end of row `row` (0 = outermost) of a squircle
/// corner with radius `r` (`corner-shape: squircle`, a superellipse with n = 4).
pub fn corner_inset(r: u32, row: u32) -> u32 {
    if row >= r {
        return 0;
    }
    // In half pixels, from the corner's center to the middle of the row.
    let big = u64::from(2 * r);
    let dy = u64::from(2 * (r - row) - 1);
    let room = big.pow(4) - dy.pow(4);
    // Largest x with x⁴ ≤ room; x ≤ 2r, so a short search.
    let mut x = 0u64;
    while (x + 1).pow(4) <= room {
        x += 1;
    }
    r - (x as u32).div_ceil(2)
}

/// Fills `area` with squircle corners of radius `r`.
pub fn fill_rounded<D>(target: &mut D, area: Rectangle, r: u32, color: Gray4) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    let Size { width, height } = area.size;
    let r = r.min(width / 2).min(height / 2);
    let (x, y) = (area.top_left.x, area.top_left.y);
    for row in 0..r {
        let inset = corner_inset(r, row);
        let span = Size::new(width - 2 * inset, 1);
        let left = x + inset as i32;
        target.fill_solid(&Rectangle::new(Point::new(left, y + row as i32), span), color)?;
        target.fill_solid(&Rectangle::new(Point::new(left, y + (height - 1 - row) as i32), span), color)?;
    }
    target.fill_solid(&Rectangle::new(Point::new(x, y + r as i32), Size::new(width, height - 2 * r)), color)
}

/// A squircle outline of `line` pixels around `area`, filled with `fill`.
pub fn outline_rounded<D>(target: &mut D, area: Rectangle, r: u32, line: u32, color: Gray4, fill: Gray4) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    fill_rounded(target, area, r, color)?;
    fill_rounded(target, area.offset(-(line as i32)), r.saturating_sub(line), fill)
}

/// A 1 px dotted horizontal line, 1 on and 2 off (`--divider`).
pub fn dotted_line<D>(target: &mut D, left: i32, y: i32, width: u32, color: Gray4) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    target.draw_iter((left..left + width as i32).step_by(3).map(|x| Pixel(Point::new(x, y), color)))
}

/// A 1 px dotted vertical line, 1 on and 2 off (`--divider-v`).
pub fn dotted_vline<D>(target: &mut D, x: i32, top: i32, height: u32, color: Gray4) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    // Fits: a line is at most the screen's 1216 px.
    target.draw_iter((top..top + height as i32).step_by(3).map(|y| Pixel(Point::new(x, y), color)))
}

/// The built-in art's size (`design/logo/kinda-art.svg`).
pub const ART_SIZE: Size = Size::new(assets::ART_SIZE.0, assets::ART_SIZE.1);
const _: () = assert!(ART_SIZE.width <= crate::SCREEN_SIZE.width && ART_SIZE.height <= crate::SCREEN_SIZE.height, "the art must fit the panel");

/// Draws the built-in art with its top-left corner at `at`, in its own grays.
pub fn art<D: DrawTarget<Color = Gray4>>(target: &mut D, at: Point) -> Result<(), D::Error> {
    target.fill_contiguous(&Rectangle::new(at, ART_SIZE), packed_grays(assets::ART_BITS, ART_SIZE.width as usize))
}

/// The pixels of a `width`-wide picture packed two a byte, the first in the
/// high nibble, rows padded to whole bytes: the layout of covers and the art.
pub(crate) fn packed_grays(packed: &[u8], width: usize) -> impl Iterator<Item = Gray4> + '_ {
    packed
        .chunks_exact(width.div_ceil(2))
        .flat_map(move |row| row.iter().flat_map(|&b| [Gray4::new(b >> 4), Gray4::new(b & 15)]).take(width))
}

/// Draws `icon` with its top-left corner at `at`. Only the icon's ink is
/// drawn; its edges blend from `paint`'s ink to its paper, as text does.
pub fn icon<D>(target: &mut D, icon: Icon, size: IconSize, at: Point, paint: impl Into<text::Paint>) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    icon_paint(target, icon, size, at, paint.into())
}

/// `icon`, compiled once for each target rather than for each kind of paint.
fn icon_paint<D>(target: &mut D, icon: Icon, size: IconSize, at: Point, paint: text::Paint) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    let side = size as usize;
    let offset = icon.offsets()[size_index(size)] as usize;
    let bits = &assets::ICON_BITS[offset..offset + side.div_ceil(2) * side];
    target.draw_iter(gray_pixels(bits, side, side, at, gray_levels(paint.ink, paint.paper)))
}

const fn size_index(size: IconSize) -> usize {
    match size {
        IconSize::S => 0,
        IconSize::M => 1,
        IconSize::L => 2,
        IconSize::Xl => 3,
    }
}

/// The luma of each ink level of text in `ink` drawn on a fill of `paper`:
/// level `n` blends the two, so a glyph's edge pixels lie between its color
/// and what is behind it, whatever gray that is.
pub(crate) fn gray_levels(ink: Gray4, paper: Gray4) -> [u8; 16] {
    let (fg, bg) = (u32::from(ink.luma()), u32::from(paper.luma()));
    let mut luma = [0u8; 16];
    for (level, out) in (0..16u32).zip(&mut luma) {
        // At most 15: it blends two levels of 0 to 15.
        *out = ((bg * (15 - level) + fg * level + 7) / 15) as u8;
    }
    luma
}

/// The inked pixels of a 4-bit bitmap (ink levels, two to a byte, first in
/// the high nibble, rows padded to bytes) placed at `at`, with `luma` from
/// `gray_levels`.
fn gray_pixels(bits: &[u8], width: usize, height: usize, at: Point, luma: [u8; 16]) -> impl Iterator<Item = Pixel<Gray4>> + '_ {
    let row_bytes = width.div_ceil(2);
    bits.chunks_exact(row_bytes.max(1)).take(height).enumerate().flat_map(move |(y, row)| {
        row.iter().enumerate().filter(|&(_, &pair)| pair != 0).flat_map(move |(i, &pair)| {
            // The high nibble is the left pixel; the low one of the last byte
            // is padding when the width is odd.
            [(i * 2, pair >> 4), (i * 2 + 1, pair & 0x0F)]
                .into_iter()
                .filter(move |&(x, level)| level != 0 && x < width)
                .map(move |(x, level)| Pixel(at + Point::new(x as i32, y as i32), Gray4::new(luma[usize::from(level)])))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn dither_keeps_black_and_white_and_scales_grays() {
        let share = |g: u8| {
            let mut n = 0;
            for y in 0..4 {
                for x in 0..4 {
                    n += u32::from(dither_ink(Gray4::new(g), x, y));
                }
            }
            n
        };
        assert_eq!(share(0), 16);
        assert_eq!(share(15), 0);
        assert_eq!(share(11), 5);
        // Darker grays ink at least as many pixels.
        for g in 1..16 {
            assert!(share(g) <= share(g - 1));
        }
    }

    #[test]
    fn squircle_corner_starts_inset_and_ends_flush() {
        assert!(corner_inset(12, 0) > 0);
        assert_eq!(corner_inset(12, 11), 0);
        assert_eq!(corner_inset(12, 12), 0);
        for row in 1..12 {
            assert!(corner_inset(12, row) <= corner_inset(12, row - 1));
        }
        // A squircle is fuller than a circle: a circle's first row is inset 8 px at r = 12.
        assert!(corner_inset(12, 0) < 8);
    }

    #[test]
    fn art_is_baked_whole_and_black() {
        let pixels: Vec<u8> = packed_grays(assets::ART_BITS, ART_SIZE.width as usize).map(|g| g.luma()).collect();
        assert_eq!(pixels.len(), (ART_SIZE.width * ART_SIZE.height) as usize);
        // The SVG's dark-mode rule turns the logo white; resvg must keep skipping
        // it, or the lock screen is white on white.
        let ink = pixels.iter().filter(|&&l| l < 8).count();
        assert!(ink * 10 > pixels.len(), "only {ink} of {} pixels are dark", pixels.len());
        assert!(pixels.contains(&0) && pixels.contains(&15));
    }

    #[test]
    fn packed_grays_reads_high_nibble_first_and_skips_row_padding() {
        // Two rows of 3 pixels: 2 bytes a row, the last low nibble is padding.
        let packed = [0x12, 0x3F, 0x45, 0x6F];
        let grays: Vec<u8> = packed_grays(&packed, 3).map(|g| g.luma()).collect();
        assert_eq!(grays, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn every_icon_size_is_baked() {
        for size in [IconSize::S, IconSize::M, IconSize::L, IconSize::Xl] {
            let side = size as usize;
            let end = Icon::Gear.offsets()[size_index(size)] as usize + side.div_ceil(2) * side;
            assert!(end <= assets::ICON_BITS.len());
        }
    }

    /// Every pixel an icon draws, by its luma.
    fn drawn(icon_: Icon, size: IconSize, color: Gray4) -> Vec<(Point, u8)> {
        struct Pixels(Vec<(Point, u8)>);
        impl OriginDimensions for Pixels {
            fn size(&self) -> Size {
                Size::new(100, 100)
            }
        }
        impl DrawTarget for Pixels {
            type Color = Gray4;
            type Error = core::convert::Infallible;
            fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
                self.0.extend(pixels.into_iter().map(|Pixel(at, c)| (at, c.luma())));
                Ok(())
            }
        }
        let mut pixels = Pixels(Vec::new());
        let Ok(()) = icon(&mut pixels, icon_, size, Point::zero(), color);
        pixels.0
    }

    #[test]
    fn icons_have_gray_edges_that_blend_into_the_other_side() {
        let black = drawn(Icon::Gear, IconSize::M, INK);
        assert!(black.iter().any(|&(_, l)| l == 0));
        assert!(black.iter().any(|&(_, l)| (1..15).contains(&l)));
        // White on black is the same picture with every gray turned over.
        let white = drawn(Icon::Gear, IconSize::M, PAPER);
        assert_eq!(black.len(), white.len());
        for (b, w) in black.iter().zip(&white) {
            assert_eq!((b.0, 15 - b.1), *w);
        }
    }

    #[test]
    fn the_battery_sits_on_whole_pixels_in_the_status_bar() {
        // Its charge bars and straight sides are solid at 30 px: no gray in
        // the middle row, where the outline and the bars stand upright.
        for battery in [Icon::Battery, Icon::Battery3, Icon::Battery2, Icon::Battery1, Icon::BatteryLow] {
            let row: Vec<u8> = drawn(battery, IconSize::S, INK).iter().filter(|(at, _)| at.y == 15).map(|&(_, l)| l).collect();
            assert!(!row.is_empty() && row.iter().all(|&l| l == 0), "{battery:?}: {row:?}");
        }
    }
}
