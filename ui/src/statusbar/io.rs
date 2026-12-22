//! What the status bar engine gets and what it gives back. Claude's file: the
//! reader fills `ReaderState`, and the drawing code reads `Rendered`. Your
//! code in `mod.rs` turns a `Config` and a `ReaderState` into a `Rendered`.

use alloc::{string::String, vec::Vec};
use core::fmt;

/// The default config, in the format `Config` parses and prints. It matches
/// the status bar in the design (`design/10-statusbar.html`), except for the
/// design's progress line along the page edge: the format has no such line,
/// and a bar can hold a `progress_bar(..)` item instead.
pub const DEFAULT: &str = "\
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
    /// `None` only when the config hides that bar with `shown=off`. A bar
    /// the config doesn't mention shows, with empty slots.
    pub top: Option<Bar>,
    pub bottom: Option<Bar>,
}

/// One bar: its three slots, and how this bar draws them. Each bar has its
/// own text size and separators.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub left: Slot,
    pub center: Slot,
    pub right: Slot,
    pub text_size: TextSize,
    /// Draw a thin line between neighbouring slots that have something.
    pub separators: bool,
}

/// What one slot shows, left to right. Empty when the slot has no items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot(pub Vec<Piece>);

/// A piece of a slot: text, the battery icon, or a progress bar. Pieces are
/// drawn edge to edge, so text carries its own spacing (`" 82%"` after the
/// icon).
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// `percent` is for an icon that shows the charge level.
    BatteryIcon { percent: u8, charging: bool },
    /// The `progress_bar(thickness)` item: a bar that fills the width the
    /// slot's other pieces leave. `fraction` is the book progress, from 0.0
    /// to 1.0.
    Progress {
        fraction: f32,
        thickness: Thickness,
        /// Draw the unread part too, as a gray track, so the bar's length
        /// shows at 0%. Set by `progress_bar(thin/track)`; off by default.
        track: bool,
    },
    /// The same with a width part, as in `progress_bar(thin/60%)`: the bar
    /// is never wider than that share of the slot.
    CappedProgress { fraction: f32, thickness: Thickness, track: bool, max_width: super::MaxWidth },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSize {
    /// 20 px (`--status-xs`).
    Small,
    /// 22 px (`--status-s`). A bar's size when its line doesn't say.
    #[default]
    Medium,
    /// 26 px (`--status-m`).
    Large,
}

/// How thick a `progress_bar(..)` item draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Thickness {
    /// 2 px.
    Thin,
    #[default]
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
/// `[charging]`) and a progress bar `[progress]`. The tests compare slots
/// this way.
impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for piece in &self.0 {
            match piece {
                Piece::Text(text) => f.write_str(text)?,
                Piece::BatteryIcon { charging: false, .. } => f.write_str("[battery]")?,
                Piece::BatteryIcon { charging: true, .. } => f.write_str("[charging]")?,
                Piece::Progress { .. } | Piece::CappedProgress { .. } => f.write_str("[progress]")?,
            }
        }
        Ok(())
    }
}
