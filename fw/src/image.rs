//! A 1-bit portrait image (684×1216) that embedded-graphics draws on, and its
//! conversion to panel frames.
//!
//! Panel layout: a gate row runs top to bottom in portrait, so portrait y is
//! the pixel within a panel row and portrait x picks the gate row, counted
//! from the right edge.

use embedded_graphics::{pixelcolor::BinaryColor, prelude::*};

use crate::epd::{self, DARKEN, FRAME_BYTES, GATE_ROWS, ROW_PIXELS};

/// Portrait width: one pixel per gate row.
pub const WIDTH: u32 = GATE_ROWS as u32;
/// Portrait height: the pixels of one gate row.
pub const HEIGHT: u32 = ROW_PIXELS as u32;
/// Bytes of one gate row here, at 1 bit per pixel.
const MONO_ROW_BYTES: usize = ROW_PIXELS / 8;
/// Size of the image buffer.
pub const BYTES: usize = GATE_ROWS * MONO_ROW_BYTES;

/// One bit per pixel, 1 = black, in panel order (gate row, then pixel).
pub struct Mono<'a> {
    bits: &'a mut [u8; BYTES],
}

impl<'a> Mono<'a> {
    /// Wraps a buffer of `BYTES`; it keeps whatever it holds.
    pub fn new(bits: &'a mut [u8; BYTES]) -> Self {
        Self { bits }
    }

    /// Makes every pixel white.
    pub fn clear(&mut self) {
        self.bits.fill(0);
    }

    /// Writes a panel frame that darkens every black pixel and leaves the rest.
    pub fn darken_frame(&self, out: &mut [u8]) {
        assert_eq!(out.len(), FRAME_BYTES);
        for (src, dst) in self.bits.chunks_exact(MONO_ROW_BYTES).zip(out.chunks_exact_mut(epd::ROW_BYTES)) {
            for (byte, pair) in src.iter().zip(dst.chunks_exact_mut(2)) {
                pair[0] = DARKEN_NIBBLE[usize::from(byte >> 4)];
                pair[1] = DARKEN_NIBBLE[usize::from(byte & 0x0F)];
            }
        }
    }
}

/// Four pixels (first in bit 3) to one panel byte (first pixel in bits 7:6):
/// `01` (darken) for each black pixel, `00` for the rest.
const DARKEN_NIBBLE: [u8; 16] = {
    let mut t = [0u8; 16];
    let mut n = 0;
    while n < 16 {
        let mut i = 0;
        while i < 4 {
            if n & (0b1000 >> i) != 0 {
                t[n] |= (DARKEN & 0b11) << (6 - 2 * i);
            }
            i += 1;
        }
        n += 1;
    }
    t
};

const _: () = assert!(
    DARKEN_NIBBLE[0b0000] == 0x00
        && DARKEN_NIBBLE[0b1111] == 0x55
        && DARKEN_NIBBLE[0b1000] == 0x40
        && DARKEN_NIBBLE[0b0001] == 0x01
);

impl OriginDimensions for Mono<'_> {
    fn size(&self) -> Size {
        Size::new(WIDTH, HEIGHT)
    }
}

impl DrawTarget for Mono<'_> {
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
