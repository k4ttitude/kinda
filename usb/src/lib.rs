//! The USB drive without its hardware: what the PC sends is parsed here and
//! answered here, and the host runs the tests. The firmware (`fw/src/usb.rs`)
//! adds the USB controller and the SD card.
//!
//! The PC sees a removable disk over USB mass storage, "Bulk-Only
//! Transport" (BOT): each command is a 31-byte wrapper from the PC
//! (`bot::Command`), then the data, then a 13-byte status back. Inside the
//! wrapper is a SCSI command (`scsi`). `transport` runs one command;
//! `session` says when the PC is connected and when the drive is over.
//!
//! Everything the PC sends is checked: a command that isn't known or asks
//! for blocks past the card's end gets a SCSI error.

#![no_std]

#[cfg(test)]
extern crate alloc;

pub mod bot;
pub mod csd;
pub mod scsi;
pub mod session;
pub mod store;
pub mod transport;
pub mod watch;

/// Bytes in a block, on the card and on USB.
pub const BLOCK: usize = 512;
/// Bytes in a full bulk packet at high speed (USB 2.0, 5.8.3).
pub const PACKET: usize = 512;
