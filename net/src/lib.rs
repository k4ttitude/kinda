//! Kinda's network protocols. Nothing here opens a connection: the firmware
//! and the emulator bring one (`embedded_io_async`), so all of it runs in
//! host tests. Everything read from a connection is outside data: sizes are
//! capped, and a bad answer is an error.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod docid;
pub mod fonts;
pub mod http;
pub mod kosync;
pub mod lockbox;
pub mod secret;
pub mod server;
pub mod sntp;
pub mod upload;
#[cfg(feature = "tls")]
pub mod tls;

#[cfg(test)]
mod testing;
