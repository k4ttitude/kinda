//! The panel's geometry, its 16-gray image and the waveform frames that turn
//! one image into another. No hardware here: the firmware sends the frames
//! (`fw/src/epd.rs`), and the host runs the tests.
//!
//! The panel (E0470A14-AF) is landscape native: 684 gate rows of 1216
//! pixels, 2 bits per pixel on an 8-bit bus, so 304 bytes per row with the
//! first pixel in bits 7:6. Per pixel `01` darkens, `10` lightens and `00`
//! leaves it alone.

#![no_std]

extern crate alloc;

pub mod drive;
pub mod handshake;
pub mod image;
pub mod retry;
pub mod schedule;
pub mod waveform;

/// Gate rows, scanned one after another by CKV.
pub const GATE_ROWS: usize = 684;
/// Pixels in one gate row.
pub const ROW_PIXELS: usize = 1216;
/// Bytes in one gate row on the bus (4 pixels per byte).
pub const ROW_BYTES: usize = ROW_PIXELS / 4;
/// Bytes in one frame, the size of the DMA buffer.
pub const FRAME_BYTES: usize = GATE_ROWS * ROW_BYTES;
/// 32-bit words in one gate row on the bus.
pub const ROW_WORDS: usize = ROW_BYTES / 4;
const _: () = assert!(ROW_BYTES.is_multiple_of(4));

/// One gate row of a frame as words. Word `i` covers bytes `4i..4i + 4` of
/// the row: written with `u32::to_le`, byte `4i + k` is bits `8k..8k + 8`. The frame builder writes a
/// word per 16 pixels, and the word type makes those stores aligned.
pub type FrameRow = [u32; ROW_WORDS];

/// A whole frame (`FRAME_BYTES`) as gate rows of words. `None` if `frame`
/// has another length or isn't 4-byte aligned. esp-hal aligns DMA buffers to
/// at least 4 bytes, and `ROW_BYTES` is a multiple of 4, so every row of the
/// frame buffer is aligned.
pub fn frame_rows(frame: &mut [u8]) -> Option<&mut [FrameRow]> {
    if frame.len() != FRAME_BYTES {
        return None;
    }
    bytemuck::try_cast_slice_mut(frame).ok()
}

/// Four pixels that each darken one step.
pub const DARKEN: u8 = 0x55;
/// Four pixels that each lighten one step.
pub const LIGHTEN: u8 = 0xAA;
/// Four pixels left alone.
pub const NOOP: u8 = 0x00;
