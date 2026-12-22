//! What Reading Stats gets and gives. Claude's file: the UI sends `Event`s
//! and the stats screen reads `Day` and `BookTotals`.

/// A time of day as the RTC gives it: seconds since 2000-01-01 00:00, local
/// time. `None` wherever a time is optional means the clock isn't set yet
/// (before the first NTP sync).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(pub u64);

impl Timestamp {
    pub const MINUTE: u64 = 60;
    pub const HOUR: u64 = 60 * 60;
    pub const DAY: u64 = 24 * 60 * 60;

    /// Days since 2000-01-01; the same number means the same date.
    pub const fn day(self) -> u64 {
        self.0 / Self::DAY
    }

    /// `minutes` later.
    pub const fn plus_minutes(self, minutes: u64) -> Self {
        Self(self.0 + minutes * Self::MINUTE)
    }
}

/// Something that happened in the reader. `book` is the book's path on the
/// card, which identifies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// The reader page was shown for this book.
    Opened { book: &'a str, at: Option<Timestamp> },
    /// A page turn; `forward` is false for going back.
    PageTurned { book: &'a str, at: Option<Timestamp>, forward: bool },
    /// The reader page was left (home, back, another book).
    Closed { book: &'a str, at: Option<Timestamp> },
    /// The device is about to sleep (power off). The open book, if any,
    /// isn't closed first.
    Sleeping { at: Option<Timestamp> },
}

/// One day's reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Day {
    pub minutes: u32,
    pub pages: u32,
}

/// One book's reading, all time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BookTotals {
    pub minutes: u32,
    pub sessions: u32,
    pub pages: u32,
}
