//! PLACEHOLDER DATA. Everything here stands in for data later milestones
//! read from the SD card, the RTC, the battery gauge and the reading stats.
//! Screens that show it say "Sample data" in the system strip. It matches the
//! mockups in `design/` (public-domain books, the same numbers).

use embedded_graphics::pixelcolor::Gray4;

use crate::statusbar::{Battery, Date, ReaderState, Time, Weekday};

/// A book as home and the library show it.
pub struct Book<'a> {
    pub title: &'a str,
    pub author: &'a str,
    /// Placeholder cover: background and text grays.
    pub cover: Gray4,
    pub cover_ink: Gray4,
}

const fn book(title: &'static str, author: &'static str, cover: u8, ink: u8) -> Book<'static> {
    Book { title, author, cover: Gray4::new(cover), cover_ink: Gray4::new(ink) }
}

pub const CURRENT: Book<'static> = book("Pride and Prejudice", "Jane Austen", 14, 0);
pub const RECENT: [Book<'static>; 4] = [
    book("Truyện Kiều", "Nguyễn Du", 10, 0),
    book("Moby-Dick", "Herman Melville", 2, 15),
    book("Frankenstein", "Mary Shelley", 1, 13),
    book("The Count of Monte Cristo", "Alexandre Dumas", 12, 0),
];
/// Books in the library beyond the recent ones ("+210 more").
pub const MORE_BOOKS: &str = "+210";

pub const CHAPTER: &str = "Chapter 22 of 61";
pub const PROGRESS_PERCENT: u32 = 38;
pub const PROGRESS_LINE: &str = "38% · 3 h 12 min left";

pub const TIME: &str = "14:32";
pub const BATTERY: &str = "82%";
pub const WIFI: bool = true;

/// Minutes read per day for the heatmap, 18 weeks of Monday to Sunday.
/// `None` is a day still to come (this week's Sunday).
pub fn minutes_read(week: usize, day: usize) -> Option<u32> {
    const THIS_WEEK: [Option<u32>; 7] = [Some(42), Some(18), Some(35), Some(20), Some(51), Some(24), None];
    if week == 17 {
        return THIS_WEEK[day];
    }
    // A fixed pseudo-random pattern, so the sample looks the same every time.
    let mut x = ((week * 7 + day) as u32 + 1).wrapping_mul(0x9E37_79B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 13;
    let choices = [0, 0, 8, 20, 25, 40, 45, 75];
    Some(choices[(x % choices.len() as u32) as usize])
}

/// Settings home rows: (label, summary line).
pub const SETTINGS_SUMMARIES: [&str; 8] = [
    "Refresh every 8 pages, darkness 70%",
    "Literata 32 px, justified",
    "Tap zones, keys, HOME hold",
    "Sleep after 10 min, lock shows book",
    "Connected to home-5G",
    "4 installed",
    "Send books from a browser",
    "Kinda 0.3.0, battery 82%",
];

/// Status bar settings values, as the default config sets them.
pub const STATUS_POSITION: &str = "Top and bottom";
pub const STATUS_PROGRESS: &str = "Thin";
pub const STATUS_SLOTS: [&str; 6] = ["Book title", "None", "Clock", "Chapter title", "Page in chapter", "Book %, battery"];

/// Reader state for the status bar preview.
pub const READER: ReaderState<'static> = ReaderState {
    book_title: "Pride and Prejudice",
    chapter_title: "Chapter 1",
    page_in_chapter: 3,
    pages_in_chapter: 14,
    page: 3,
    book_progress: 0.0149,
    chapter_progress: 0.214,
    minutes_left_in_chapter: Some(12),
    minutes_left_in_book: Some(192),
    battery: Some(Battery { percent: 82, charging: false }),
    time: Some(Time { hour: 14, minute: 32 }),
    date: Some(Date { month: 12, day: 6, weekday: Weekday::Saturday }),
};

/// Sample text for previews, until M2 lays out real pages.
pub const PREVIEW_TEXT: &str = "…must be in want of a wife. However little known the feelings or views of such a man may be on his first entering a neighbourhood, this truth is so well fixed.";
