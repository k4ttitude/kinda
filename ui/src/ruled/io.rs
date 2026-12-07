//! What the Ruled Lines code gets. Claude's file: the reader fills these,
//! and the tests use the same numbers.

use embedded_graphics::pixelcolor::Gray4;

pub use crate::reader::layout::LineBox;

/// Rows between a line's baseline and the top of its rule. With the default
/// 32 px Literata on a 48 px line this puts the rule where the design has it
/// (`design/kinda.css`, `--rule-dashed`: 7 px above the line box's bottom).
pub const GAP: i32 = 5;

/// A dash: `DASH_ON` px drawn, then `DASH_OFF` px skipped, from the line's
/// left edge (the design's 16 px pattern).
pub const DASH_ON: i32 = 10;
pub const DASH_OFF: i32 = 6;

/// A dot is a square as big as the thickness, followed by a gap of twice
/// that, from the line's left edge (like the UI's dotted dividers, 1 on 2 off).
pub const DOT_GAP_FACTOR: i32 = 2;

/// The reader's Ruled Lines settings (`design/11-ruled-lines.html`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    pub style: Style,
    /// 1 to 3 px.
    pub thickness: u8,
    pub darkness: Darkness,
    /// Keep ruling below the last text line, down to the text area's bottom.
    pub to_bottom: bool,
}

impl Default for Settings {
    /// The design's sample (`06-reader-ruled.html`), switched off.
    fn default() -> Self {
        Self { on: false, style: Style::Dashed, thickness: 2, darkness: Darkness::Black, to_bottom: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Solid,
    Dashed,
    Dotted,
}

/// Black, or a gray level for pages that get a full refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Darkness {
    Black,
    /// A panel gray, 1 (darkest) to 14 (lightest).
    Gray(u8),
}

impl Darkness {
    pub fn color(self) -> Gray4 {
        match self {
            Darkness::Black => Gray4::new(0),
            Darkness::Gray(level) => Gray4::new(level.clamp(1, 14)),
        }
    }
}
