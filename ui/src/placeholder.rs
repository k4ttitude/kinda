//! PLACEHOLDER DATA. Everything here stands in for data later milestones
//! read from the SD card, the RTC, the battery gauge and the reading stats.
//! Screens that show it say "Preview build" in the system strip. It matches the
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


pub const WIFI: bool = true;

/// Settings home's summary lines, but About's, which is the real version.
pub const SETTINGS_SUMMARIES: [&str; 7] = [
    "Refresh every 8 pages, darkness 70%",
    "Literata 32 px, justified",
    "Tap zones, keys, HOME hold",
    "Sleep after 10 min, lock shows book",
    "Connected to home-5G",
    "4 installed",
    "Send books from a browser",
];

/// Reader state for the status bar preview, at the place home shows.
pub const READER: ReaderState<'static> = ReaderState {
    book_title: "Pride and Prejudice",
    chapter_title: "Chapter 22",
    page_in_chapter: 3,
    pages_in_chapter: 14,
    page: 153,
    // Far enough in that a progress bar shows in the preview.
    book_progress: 0.38,
    chapter_progress: 0.214,
    minutes_left_in_chapter: Some(12),
    minutes_left_in_book: Some(192),
    battery: Some(Battery { percent: 82, charging: false }),
    time: Some(Time { hour: 14, minute: 32 }),
    date: Some(Date { month: 12, day: 6, weekday: Weekday::Saturday }),
};

/// Sample text for previews, until M2 lays out real pages.
pub const PREVIEW_TEXT: &str = "…must be in want of a wife. However little known the feelings or views of such a man may be on his first entering a neighbourhood, this truth is so well fixed.";
