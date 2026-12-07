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

pub mod image;
pub mod waveform;

/// Gate rows, scanned one after another by CKV.
pub const GATE_ROWS: usize = 684;
/// Pixels in one gate row.
pub const ROW_PIXELS: usize = 1216;
/// Bytes in one gate row on the bus (4 pixels per byte).
pub const ROW_BYTES: usize = ROW_PIXELS / 4;
/// Bytes in one frame, the size of the DMA buffer.
pub const FRAME_BYTES: usize = GATE_ROWS * ROW_BYTES;

/// Four pixels that each darken one step.
pub const DARKEN: u8 = 0x55;
/// Four pixels that each lighten one step.
pub const LIGHTEN: u8 = 0xAA;
/// Four pixels left alone.
pub const NOOP: u8 = 0x00;
