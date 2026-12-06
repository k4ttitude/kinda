//! Exercise 1: the status bar engine. **This file is yours.**
//!
//! Turn a status bar config (text, see `io::DEFAULT` and the tests) into what
//! the reader draws, and print a config back as text so it can be saved.
//!
//! - `Item`: one variant per status bar item. Names in the config are
//!   snake_case: `clock`, `date`, `battery`, `battery_icon`,
//!   `battery_percent`, `book_title`, `chapter_title`, `page_in_chapter`,
//!   `page`, `book_percent`, `chapter_percent`, `chapter_time_left`,
//!   `book_time_left`.
//! - `Config`: the parsed config. `FromStr` parses it, `Display` prints it.
//! - `Config::render`: config plus reader state to a `Rendered`.
//!
//! What "done" means is in `tests.rs`. Run them with
//! `cargo test -p kinda-ui statusbar -- --ignored`, and remove the
//! `#[ignore]` lines there as tests start passing. When all pass, set
//! `IMPLEMENTED` to `true`: the Status bar settings screen then previews your
//! output (Settings, Reader defaults, Status bar).
//!
//! You may change everything in this file except the public signatures the
//! tests and the settings screen call. The types in `io.rs` are the
//! interface; ask if one is in your way.

mod io;
#[cfg(test)]
mod tests;

use core::{fmt, str::FromStr};

pub use io::*;

/// Set to `true` when your engine works. Until then the settings screen
/// shows a placeholder instead of calling `todo!()` code.
pub const IMPLEMENTED: bool = false;

/// One thing the status bar can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// Replace with one variant per item.
    Todo,
}

/// A status bar config: position, text size, separators, progress bar, and
/// the items in each slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {}

/// Why a config or an item name didn't parse.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {}

impl FromStr for Item {
    type Err = ParseError;

    fn from_str(_s: &str) -> Result<Self, Self::Err> {
        todo!("exercise 1: parse an item name")
    }
}

impl fmt::Display for Item {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!("exercise 1: print an item name")
    }
}

impl FromStr for Config {
    type Err = ParseError;

    fn from_str(_s: &str) -> Result<Self, Self::Err> {
        todo!("exercise 1: parse a config")
    }
}

impl fmt::Display for Config {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!("exercise 1: print a config")
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!("exercise 1: say what's wrong, and where")
    }
}

impl Config {
    /// What the status bar shows for this config and `state`.
    pub fn render(&self, _state: &ReaderState<'_>) -> Rendered {
        todo!("exercise 1: format the items")
    }
}
