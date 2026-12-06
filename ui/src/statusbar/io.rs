//! What the status bar engine gets and what it gives back. Claude's file: the
//! reader fills `ReaderState`, and the drawing code reads `Rendered`. Your
//! code in `mod.rs` turns a `Config` and a `ReaderState` into a `Rendered`.

use alloc::{string::String, vec::Vec};
use core::fmt;

/// The default config, in the format `Config` parses and prints. It matches
/// the status bar in the design (`design/10-statusbar.html`).
pub const DEFAULT: &str = "\
position: both
size: medium
separators: off
progress: thin
top: left=book_title right=clock
bottom: left=chapter_title center=page_in_chapter right=book_percent,battery
";

/// Everything the status bar can show, as the reader knows it right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReaderState<'a> {
    pub book_title: &'a str,
    pub chapter_title: &'a str,
    /// The page within the chapter, from 1.
    pub page_in_chapter: u32,
    pub pages_in_chapter: u32,
    /// The stable page number in the book, from 1.
    pub page: u32,
    /// How far into the book, from 0.0 to 1.0.
    pub book_progress: f32,
    /// How far into the chapter, from 0.0 to 1.0.
    pub chapter_progress: f32,
    /// Estimated reading time left, in minutes. `None` until there's enough
    /// reading history to estimate.
    pub minutes_left_in_chapter: Option<u32>,
    pub minutes_left_in_book: Option<u32>,
    /// `None` when the battery can't be read.
    pub battery: Option<Battery>,
    /// `None` when the clock isn't set (before the first NTP sync).
    pub time: Option<Time>,
    pub date: Option<Date>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    /// 0 to 100.
    pub percent: u8,
    pub charging: bool,
}

/// Time of day, 24-hour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Time {
    pub hour: u8,
    pub minute: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    pub weekday: Weekday,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

/// The status bar, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    /// `None` when the config hides that bar.
    pub top: Option<Bar>,
    pub bottom: Option<Bar>,
    pub text_size: TextSize,
    /// Draw a thin line between neighbouring slots that have something.
    pub separators: bool,
    /// The book progress line along the bottom of the page. `None` when off
    /// or when both bars are hidden.
    pub progress: Option<ProgressBar>,
}

/// One bar's three slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub left: Slot,
    pub center: Slot,
    pub right: Slot,
}

/// What one slot shows, left to right. Empty when the slot has no items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot(pub Vec<Piece>);

/// A piece of a slot: text, or the battery icon. Pieces are drawn edge to
/// edge, so text carries its own spacing (`" 82%"` after the icon).
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// `percent` is for an icon that shows the charge level.
    BatteryIcon { percent: u8, charging: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    /// 20 px (`--status-xs`).
    Small,
    /// 22 px (`--status-s`).
    Medium,
    /// 26 px (`--status-m`).
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressBar {
    /// How much of the bar is drawn, from 0.0 to 1.0: the book progress.
    pub fraction: f32,
    pub thickness: Thickness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thickness {
    /// 2 px.
    Thin,
    /// 4 px.
    Normal,
    /// 8 px.
    Thick,
}

impl Thickness {
    pub const fn pixels(self) -> u32 {
        match self {
            Thickness::Thin => 2,
            Thickness::Normal => 4,
            Thickness::Thick => 8,
        }
    }
}

/// A slot as plain text, with the battery icon written `[battery]` (or
/// `[charging]`). The tests compare slots this way.
impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for piece in &self.0 {
            match piece {
                Piece::Text(text) => f.write_str(text)?,
                Piece::BatteryIcon { charging: false, .. } => f.write_str("[battery]")?,
                Piece::BatteryIcon { charging: true, .. } => f.write_str("[charging]")?,
            }
        }
        Ok(())
    }
}
