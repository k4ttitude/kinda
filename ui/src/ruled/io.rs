//! What the Ruled Lines code gets: the reader and the settings screen fill
//! these, and the tests use the same numbers.

use embedded_graphics::pixelcolor::Gray4;
use serde::{Deserialize, Serialize};

pub use crate::reader::layout::LineBox;

/// Rows between a line's baseline and the top of its rule. With the default
/// 32 px Literata on a 48 px line this puts the rule where the design has it
/// (`design/kinda.css`, `--rule-dashed`: 7 px above the line box's bottom).
pub const GAP: i32 = 5;

/// A dash: `DASH_ON` px drawn, then `DASH_OFF` px skipped, from the line's
/// left edge (the design's 16 px pattern).
pub const DASH_ON: i32 = 10;
pub const DASH_OFF: i32 = 6;
/// From one dash to the next. Fits: two small positive constants.
pub(super) const DASH_STEP: usize = (DASH_ON + DASH_OFF) as usize;

/// A dot is a square as big as the thickness, followed by a gap of twice
/// that, from the line's left edge (like the UI's dotted dividers, 1 on 2 off).
pub const DOT_GAP_FACTOR: i32 = 2;
/// From one dot to the next, in dots. Fits: a small positive constant.
pub(super) const DOT_STEP_FACTOR: usize = 1 + DOT_GAP_FACTOR as usize;

/// How thick a rule can be, in px.
pub const MIN_THICKNESS: u8 = 1;
pub const MAX_THICKNESS: u8 = 3;

/// The reader's Ruled Lines settings (`design/11-ruled-lines.html`), saved
/// as `ruled` in `/.kinda/state.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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

impl Settings {
    /// Every value in the range the settings screen offers: a saved file can
    /// hold any number. A gray snaps to the nearer of the two offered.
    #[must_use]
    pub fn clamped(self) -> Self {
        let darkness = match self.darkness {
            Darkness::Black => Darkness::Black,
            Darkness::Gray(level) if level.abs_diff(DARK) <= level.abs_diff(LIGHT) => Darkness::Gray(DARK),
            Darkness::Gray(_) => Darkness::Gray(LIGHT),
        };
        Self { thickness: self.thickness.clamp(MIN_THICKNESS, MAX_THICKNESS), darkness, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    Solid,
    Dashed,
    Dotted,
}

/// The two grays the settings screen offers: a dark gray that still reads as
/// a line, and the light gray of the UI's control outlines (`STROKE`).
pub const DARK: u8 = 6;
pub const LIGHT: u8 = 11;

/// Black, or a gray. A page turn drives every change to or from a gray (the
/// letters' edges need it), so a gray rule takes no full refresh. A rule at
/// the same place on both pages isn't driven again until the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Darkness {
    Black,
    /// A gray luma, 1 (darkest) to 14 (lightest).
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
