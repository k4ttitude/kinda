//! A 1-bit portrait image (684×1216) that embedded-graphics draws on, and the
//! panel frame that turns one image into another.
//!
//! Panel layout: a gate row runs top to bottom in portrait, so portrait y is
//! the pixel within a panel row and portrait x picks the gate row, counted
//! from the right edge.

use alloc::{boxed::Box, vec};

use embedded_graphics::{pixelcolor::BinaryColor, prelude::*};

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
    pub fn clear(&mut self) {
        self.bits.fill(0);
    }

    /// Makes this image a copy of `other`.
    pub fn copy_from(&mut self, other: &Mono) {
        self.bits.copy_from_slice(&other.bits[..]);
    }

    /// Writes a panel frame that turns `self` into `next`: it darkens pixels
    /// that turn black, lightens pixels that turn white and leaves the rest.
    pub fn update_frame(&self, next: &Mono, out: &mut [u8]) {
        assert_eq!(out.len(), FRAME_BYTES);
        let rows = self.bits.chunks_exact(MONO_ROW_BYTES).zip(next.bits.chunks_exact(MONO_ROW_BYTES));
        for ((old, new), dst) in rows.zip(out.chunks_exact_mut(epd::ROW_BYTES)) {
            for ((&old, &new), pair) in old.iter().zip(new).zip(dst.chunks_exact_mut(2)) {
                pair[0] = UPDATE[usize::from((old & 0xF0) | (new >> 4))];
                pair[1] = UPDATE[usize::from((old << 4) | (new & 0x0F))];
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

impl OriginDimensions for Mono {
    fn size(&self) -> Size {
        Size::new(WIDTH, HEIGHT)
    }
}

impl DrawTarget for Mono {
    type Color = BinaryColor;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<BinaryColor>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, color) in pixels {
            let (Ok(x), Ok(y)) = (usize::try_from(p.x), usize::try_from(p.y)) else { continue };
            if x >= GATE_ROWS || y >= ROW_PIXELS {
                continue;
            }
            // Gate row 0 is the right edge in portrait.
            let i = (GATE_ROWS - 1 - x) * MONO_ROW_BYTES + y / 8;
            let bit = 0x80 >> (y % 8);
            match color {
                BinaryColor::On => self.bits[i] |= bit,
                BinaryColor::Off => self.bits[i] &= !bit,
            }
        }
        Ok(())
    }
}
