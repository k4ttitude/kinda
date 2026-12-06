//! A 1-bit portrait image (684×1216) that the UI draws on, and the panel
//! frame that turns one image into another.
//!
//! The UI draws 16 grays (`Gray4`). Until the panel has grayscale waveforms,
//! grays are dithered to black and white here, with the same pattern the
//! emulator's panel preview uses.
//!
//! Panel layout: a gate row runs top to bottom in portrait, so portrait y is
//! the pixel within a panel row and portrait x picks the gate row, counted
//! from the right edge.

use alloc::{boxed::Box, vec};
use core::ops::Range;

use embedded_graphics::{
    pixelcolor::{Gray4, GrayColor},
    prelude::*,
    primitives::Rectangle,
};
use kinda_ui::gfx::dither_ink;

use crate::epd::{self, DARKEN, FRAME_BYTES, GATE_ROWS, LIGHTEN, NOOP, ROW_PIXELS};

/// Portrait width: one pixel per gate row.
pub const WIDTH: u32 = GATE_ROWS as u32;
/// Portrait height: the pixels of one gate row.
pub const HEIGHT: u32 = ROW_PIXELS as u32;
const _: () = assert!(
    WIDTH == kinda_ui::SCREEN_SIZE.width && HEIGHT == kinda_ui::SCREEN_SIZE.height,
    "the image must match the UI's screen size"
);
/// Bytes of one gate row here, at 1 bit per pixel.
const MONO_ROW_BYTES: usize = ROW_PIXELS / 8;
/// Size of the image buffer.
const BYTES: usize = GATE_ROWS * MONO_ROW_BYTES;
// `update_frame` splits rows into whole chunks and drops any remainder.
const _: () = assert!(ROW_PIXELS.is_multiple_of(8) && epd::ROW_BYTES == 2 * MONO_ROW_BYTES);

/// One bit per pixel, 1 = black, in panel order (gate row, then pixel).
pub struct Mono {
    bits: Box<[u8; BYTES]>,
}

impl Mono {
    /// A white image, on the heap (104 KB).
    pub fn new() -> Self {
        let bits = vec![0u8; BYTES].into_boxed_slice().try_into().expect("length is BYTES");
        Self { bits }
    }

    /// Makes every pixel white.
    pub fn clear_white(&mut self) {
        self.bits.fill(0);
    }

    fn rows(&self) -> &[[u8; MONO_ROW_BYTES]] {
        self.bits.as_chunks::<MONO_ROW_BYTES>().0
    }

    /// The gate rows where `self` and `other` differ, first to last; `None`
    /// when they are the same.
    pub fn changed_rows(&self, other: &Mono) -> Option<Range<usize>> {
        let differs = |(a, b): (&[u8; MONO_ROW_BYTES], &[u8; MONO_ROW_BYTES])| a != b;
        let pairs = || self.rows().iter().zip(other.rows());
        let first = pairs().position(differs)?;
        let last = GATE_ROWS - 1 - pairs().rev().position(differs)?;
        Some(first..last + 1)
    }

    /// Copies `rows` of `other` into this image.
    pub fn copy_rows(&mut self, other: &Mono, rows: Range<usize>) {
        let bytes = rows.start * MONO_ROW_BYTES..rows.end * MONO_ROW_BYTES;
        self.bits[bytes.clone()].copy_from_slice(&other.bits[bytes]);
    }

    /// Writes the panel frame rows `rows` that turn `self` into `next`: they
    /// darken pixels that turn black, lighten pixels that turn white and leave
    /// the rest. Frame rows outside `rows` are left as they are.
    pub fn update_frame(&self, next: &Mono, out: &mut [u8], rows: Range<usize>) {
        assert_eq!(out.len(), FRAME_BYTES);
        let old_rows = &self.rows()[rows.clone()];
        let new_rows = &next.rows()[rows.clone()];
        let dst_rows = &mut out.as_chunks_mut::<{ epd::ROW_BYTES }>().0[rows];
        for ((old, new), dst) in old_rows.iter().zip(new_rows).zip(dst_rows) {
            let (pairs, _) = dst.as_chunks_mut::<2>();
            for ((&old, &new), pair) in old.iter().zip(new).zip(pairs) {
                *pair = [
                    UPDATE[usize::from((old & 0xF0) | (new >> 4))],
                    UPDATE[usize::from((old << 4) | (new & 0x0F))],
                ];
            }
        }
    }
}

/// Four old pixels (high nibble) and the same four new pixels (low nibble),
/// first pixel in each nibble's top bit, to one panel byte (first pixel in
/// bits 7:6).
const UPDATE: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut index = 0;
    while index < 256 {
        let mut pixel = 0;
        while pixel < 4 {
            let old = index & (0x80 >> pixel) != 0;
            let new = index & (0x08 >> pixel) != 0;
            let action = match (old, new) {
                (false, true) => DARKEN,
                (true, false) => LIGHTEN,
                _ => NOOP,
            };
            table[index] |= (action & 0b11) << (6 - 2 * pixel);
            pixel += 1;
        }
        index += 1;
    }
    table
};

const _: () = assert!(
    UPDATE[0x00] == 0x00 // white stays white
        && UPDATE[0xFF] == 0x00 // black stays black
        && UPDATE[0x0F] == 0x55 // white to black: darken all four
        && UPDATE[0xF0] == 0xAA // black to white: lighten all four
        && UPDATE[0x08] == 0x40 // first pixel turns black
        && UPDATE[0x10] == 0x02 // last pixel turns white
);

/// The 8 pixels of a byte at portrait column `x` filled with `color`: the
/// dither pattern repeats every 4 pixels, so it is the same for every
/// byte-aligned group of 8 in a column.
fn fill_byte(color: Gray4, x: i32) -> u8 {
    match color.luma() {
        0 => 0xFF,
        15 => 0x00,
        _ => (0..8).filter(|&y| dither_ink(color, x, y)).fold(0, |b, y| b | (0x80 >> y)),
    }
}

impl OriginDimensions for Mono {
    fn size(&self) -> Size {
        Size::new(WIDTH, HEIGHT)
    }
}

impl DrawTarget for Mono {
    type Color = Gray4;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, color) in pixels {
            let (Ok(x), Ok(y)) = (usize::try_from(p.x), usize::try_from(p.y)) else { continue };
            if x >= GATE_ROWS || y >= ROW_PIXELS {
                continue;
            }
            // Gate row 0 is the right edge in portrait.
            let i = (GATE_ROWS - 1 - x) * MONO_ROW_BYTES + y / 8;
            let bit = 0x80 >> (y % 8);
            if dither_ink(color, p.x, p.y) {
                self.bits[i] |= bit;
            } else {
                self.bits[i] &= !bit;
            }
        }
        Ok(())
    }

    /// Byte at a time: a rectangle is a run of bytes in each gate row.
    fn fill_solid(&mut self, area: &Rectangle, color: Gray4) -> Result<(), Self::Error> {
        let area = area.intersection(&self.bounding_box());
        let Some(end) = area.bottom_right() else { return Ok(()) };
        let (y0, y1) = (area.top_left.y as usize, end.y as usize);
        let (first, last) = (y0 / 8, y1 / 8);
        // Bits of the first and last byte that are inside the rectangle.
        let head = 0xFFu8 >> (y0 % 8);
        let tail = 0xFFu8 << (7 - y1 % 8);
        for x in area.top_left.x..=end.x {
            let pattern = fill_byte(color, x);
            let row = &mut self.bits[(GATE_ROWS - 1 - x as usize) * MONO_ROW_BYTES..][..MONO_ROW_BYTES];
            let blend = |byte: &mut u8, mask: u8| *byte = (*byte & !mask) | (pattern & mask);
            if first == last {
                blend(&mut row[first], head & tail);
            } else {
                blend(&mut row[first], head);
                row[first + 1..last].fill(pattern);
                blend(&mut row[last], tail);
            }
        }
        Ok(())
    }
}
