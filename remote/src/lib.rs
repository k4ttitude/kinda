//! The remote control for tests: a PC sends lines over the serial port that
//! carries the log, and Kinda acts on them as on touches and keys. The
//! firmware has it only with its `remote` feature (`fw/src/remote.rs`).
//!
//! `line` collects bytes into lines, `command` reads a line, and `sandbox`
//! keeps a test's reading place, stats and settings away from the user's.
//! Everything that comes in is checked: a line that makes no sense gets an
//! error answer.

#![no_std]

extern crate alloc;

pub mod command;
pub mod line;
pub mod sandbox;
