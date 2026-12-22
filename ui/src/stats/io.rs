//! What Reading Stats gets and gives: the UI sends `Event`s, the stats
//! screen reads `Day` and `BookTotals`, and the status bar's time left comes
//! from a `Pace`.

/// A time of day as the RTC gives it: seconds since 2000-01-01 00:00, local
/// time. `None` wherever a time is optional means the clock isn't set yet
/// (until it's set by hand under Settings, Display).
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

/// How fast a book is read: `pages` page turns took `minutes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    pub(super) minutes: u32,
    pub(super) pages: u32,
}

/// How much reading a pace needs before it means something.
const PACE_MIN_MINUTES: u32 = 5;
const PACE_MIN_PAGES: u32 = 10;

impl Pace {
    /// `None` when that's too little reading to tell.
    #[must_use]
    pub fn new(minutes: u32, pages: u32) -> Option<Self> {
        (minutes >= PACE_MIN_MINUTES && pages >= PACE_MIN_PAGES).then_some(Self { minutes, pages })
    }

    #[must_use]
    pub fn pages_per_hour(self) -> u32 {
        // Never 0 minutes, but a division mustn't panic on it.
        let per_hour = u64::from(self.pages).saturating_mul(60) / u64::from(self.minutes.max(1));
        u32::try_from(per_hour).unwrap_or(u32::MAX)
    }

    /// The minutes `pages` more pages take, rounded up, so the last pages
    /// never say 0.
    #[must_use]
    pub fn minutes_for(self, pages: u32) -> u32 {
        let minutes = u64::from(pages).saturating_mul(u64::from(self.minutes)).div_ceil(u64::from(self.pages.max(1)));
        u32::try_from(minutes).unwrap_or(u32::MAX)
    }
}
