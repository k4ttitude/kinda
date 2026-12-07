//! Exercise 2: Ruled Lines. **This file is yours.**
//!
//! Draw a line under each text line of the page, like ruled notebook paper,
//! following `Settings` (in `io.rs`): solid, dashed or dotted; 1 to 3 px
//! thick; black or a gray; and optionally continuing below the last text
//! line down to the bottom of the text area.
//!
//! The reader gives you the page's text lines as an iterator of `LineBox`es
//! (baseline, left and right edge, line height) and a `DrawTarget`. Where the
//! line goes and what the dash patterns are is in `io.rs`; what "done" means
//! is in `tests.rs`. Run them with `cargo test -p kinda-ui ruled -- --ignored`,
//! and remove each `#[ignore]` as a test starts passing. When all pass, set
//! `IMPLEMENTED` to `true`: the reader then draws your lines under the text
//! when Ruled Lines are on.
//!
//! You may change everything in this file except the signature of `draw`,
//! which the reader calls. Ask if something in `io.rs` is in your way.

mod io;
#[cfg(test)]
mod tests;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

pub use io::*;

/// Set to `true` when your lines work. Until then the reader doesn't call
/// `draw`, which would hit `todo!()`.
pub const IMPLEMENTED: bool = false;

/// Draws the rules for `lines` (top to bottom) on `target`. `area` is the
/// page's text area. A text line's rule spans that line's box; with
/// `settings.to_bottom`, rules continue below the last line at its line
/// height, spanning the area's width. No rule is drawn that wouldn't fit
/// inside the area.
pub fn draw<D>(lines: impl Iterator<Item = LineBox>, settings: &Settings, area: Rectangle, target: &mut D) -> Result<(), D::Error>
where
    D: DrawTarget<Color = Gray4>,
{
    let _ = (lines, settings, area, target);
    todo!("exercise 2: draw the rules")
}
