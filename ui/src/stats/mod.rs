//! Reading Stats (M11): turns the reader's events (book opened, page turned,
//! book closed, going to sleep) into reading sessions and keeps what they
//! add up to: minutes and pages per day and per book.
//!
//! The `Tracker` owns the history and the open session. A session joins the
//! history when it ends. Two files hold them, under `/.kinda/stats/`:
//!
//! - `history.json`, written when a session ends;
//! - `session.json`, the open session, written every few minutes of reading.
//!   It is a few hundred bytes, so a long history doesn't slow reading down.
//!
//! The device powers off hard, so `load` adds a session the history doesn't
//! hold yet. Sessions are numbered: the history names the last one it holds,
//! which keeps a session from counting twice when the power goes between
//! the two writes.

mod history;
mod io;
#[cfg(test)]
mod more_tests;
#[cfg(test)]
mod tests;

use alloc::{string::String, vec::Vec};

use crate::storage::{Storage, StorageError};
pub use history::BookRead;
use history::{History, Session};
pub use io::*;

/// Reading time not on the card yet, in seconds, before a page turn saves
/// the session: under the 5 minutes a power cut may lose.
const SAVE_EVERY_S: u64 = 4 * Timestamp::MINUTE;
/// The same in pages, for when the clock isn't set and no time adds up.
const SAVE_EVERY_PAGES: u32 = 20;
/// The longest time between two events that counts as reading. A longer one
/// is a book left open, or the clock set forward.
const MAX_GAP_S: u64 = Timestamp::HOUR;

/// The reading history and the open session, if any.
pub struct Tracker {
    history: History,
    /// `history` holds something the card doesn't.
    unsaved: bool,
    open: Option<Open>,
}

/// The session being read.
struct Open {
    session: Session,
    /// The last event with a time.
    last: Option<Timestamp>,
    /// What `session.json` lacks.
    unsaved_s: u64,
    unsaved_pages: u32,
}

impl Open {
    /// Counts the time up to `at`.
    fn advance(&mut self, at: Option<Timestamp>) {
        let Some(at) = at else { return };
        let gap = self.last.and_then(|last| at.0.checked_sub(last.0)).filter(|&gap| gap <= MAX_GAP_S).unwrap_or(0);
        self.session.seconds = self.session.seconds.saturating_add(gap);
        self.unsaved_s = self.unsaved_s.saturating_add(gap);
        self.session.day.get_or_insert(at.day());
        self.last = Some(at);
    }
}

impl Tracker {
    /// The history saved on the card; an empty one when there is none yet
    /// (no stats files).
    ///
    /// # Errors
    ///
    /// When the card can't be read, or a damaged history can't be set aside:
    /// the UI then tries again later instead of starting empty and saving
    /// over the real history.
    pub fn load(storage: &mut impl Storage) -> Result<Self, StorageError> {
        let mut history = History::load(storage)?;
        // A session cut by a power loss is the one after the history's last,
        // or any one when the history is lost or damaged. It stays in its
        // file until the history that holds it is saved.
        let next = |s: &Session| if history.last_session == 0 { s.id > 0 } else { history.last_session.checked_add(1) == Some(s.id) };
        let cut = Session::load(storage)?.filter(next);
        let mut unsaved = cut.is_some();
        if let Some(session) = cut {
            history.add(session);
        }
        // Only a damaged file runs out of numbers.
        if history.last_session == u32::MAX {
            history.renumber();
            unsaved = true;
        }
        Ok(Self { history, unsaved, open: None })
    }

    /// Takes one event from the reader, and saves what needs saving. A write
    /// that fails is tried again at a later event.
    pub fn record(&mut self, event: Event<'_>, storage: &mut impl Storage) {
        match event {
            Event::Opened { book, at } => {
                self.end(at);
                self.start(book, at);
                self.save(storage);
            }
            Event::PageTurned { book, at, forward } => {
                if self.open.as_ref().is_none_or(|open| open.session.book != book) {
                    self.end(at);
                    self.start(book, at);
                }
                if let Some(open) = &mut self.open {
                    open.advance(at);
                    if forward {
                        open.session.pages = open.session.pages.saturating_add(1);
                        open.unsaved_pages = open.unsaved_pages.saturating_add(1);
                    }
                }
                self.save_session(storage);
            }
            Event::Closed { book, at } => {
                if self.open.as_ref().is_some_and(|open| open.session.book == book) {
                    self.end(at);
                }
                self.save(storage);
            }
            Event::Sleeping { at } => {
                self.end(at);
                self.save(storage);
            }
        }
    }

    fn start(&mut self, book: &str, at: Option<Timestamp>) {
        let session = Session { id: self.history.last_session.saturating_add(1), book: String::from(book), day: at.map(Timestamp::day), seconds: 0, pages: 0, pages_left: None };
        self.open = Some(Open { session, last: at, unsaved_s: 0, unsaved_pages: 0 });
    }

    /// Ends the open session at `at` and adds it to the history. One without
    /// a minute or a page, a glance at the book, doesn't count.
    fn end(&mut self, at: Option<Timestamp>) {
        let Some(mut open) = self.open.take() else { return };
        open.advance(at);
        if open.session.minutes() > 0 || open.session.pages > 0 {
            self.history.add(open.session);
            self.unsaved = true;
        }
    }

    /// Writes the history if it changed.
    fn save(&mut self, storage: &mut impl Storage) {
        if self.unsaved {
            self.unsaved = self.history.save(storage).is_err();
        }
    }

    /// Writes the open session once enough of it is only in memory.
    fn save_session(&mut self, storage: &mut impl Storage) {
        let due = |open: &Open| open.unsaved_s >= SAVE_EVERY_S || open.unsaved_pages >= SAVE_EVERY_PAGES;
        if !self.open.as_ref().is_some_and(due) {
            return;
        }
        // The file may still be the only place of an earlier session.
        self.save(storage);
        if let Some(open) = self.open.as_mut().filter(|_| !self.unsaved)
            && open.session.save(storage).is_ok()
        {
            open.unsaved_s = 0;
            open.unsaved_pages = 0;
        }
    }

    /// The reading on day `day` (`Timestamp::day`), the open session's too.
    #[must_use]
    pub fn day(&self, day: u64) -> Day {
        let mut total = self.history.day(day);
        if let Some(open) = self.open.as_ref().filter(|open| open.session.day == Some(day)) {
            total.minutes = total.minutes.saturating_add(open.session.minutes());
            total.pages = total.pages.saturating_add(open.session.pages);
        }
        total
    }

    /// Minutes read and pages turned on the day of `now`.
    #[must_use]
    pub fn today(&self, now: Timestamp) -> Day {
        self.day(now.day())
    }

    /// Minutes read on each of the 7 days ending on the day of `now`,
    /// oldest first.
    #[must_use]
    pub fn week(&self, now: Timestamp) -> [u32; 7] {
        // Fits: 0 to 6.
        core::array::from_fn(|i| now.day().checked_sub(6 - i as u64).map_or(0, |day| self.day(day).minutes))
    }

    /// Days in a row with any reading, ending today, or yesterday if
    /// there's no reading today yet.
    #[must_use]
    pub fn streak(&self, now: Timestamp) -> u32 {
        let read = |day: u64| self.day(day) != Day::default();
        let today = now.day();
        let Some(last) = (if read(today) { Some(today) } else { today.checked_sub(1) }) else { return 0 };
        let days = (0..=last).rev().take_while(|&day| read(day)).count();
        // Fits: at most the days the history keeps, and today.
        u32::try_from(days).unwrap_or(u32::MAX)
    }

    /// How many of the days `from..=to` had any reading.
    #[must_use]
    pub fn active_days(&self, from: u64, to: u64) -> u32 {
        // Fits: the caller asks for a month.
        u32::try_from((from..=to).filter(|&day| self.day(day) != Day::default()).count()).unwrap_or(u32::MAX)
    }

    /// Minutes read in all, the books no longer listed too.
    #[must_use]
    pub fn total_minutes(&self) -> u64 {
        self.history.minutes.saturating_add(self.open.as_ref().map_or(0, |open| u64::from(open.session.minutes())))
    }

    /// Totals for the book at `path`, if it was ever read. The open session
    /// counts once it ends.
    #[must_use]
    pub fn book(&self, path: &str) -> Option<BookTotals> {
        self.history.book(path).map(|b| BookTotals { minutes: b.minutes, sessions: b.sessions, pages: b.pages })
    }

    /// The books read, the last one read first.
    #[must_use]
    pub fn books(&self) -> Vec<&BookRead> {
        let mut books: Vec<&BookRead> = self.history.books.iter().filter(|b| b.sessions > 0).collect();
        books.sort_unstable_by_key(|b| core::cmp::Reverse(b.last_session));
        books
    }

    /// How many books `books` gives.
    #[must_use]
    pub fn book_count(&self) -> usize {
        self.history.books.iter().filter(|b| b.sessions > 0).count()
    }

    /// How fast the book at `path` is read: its own pace once enough of it
    /// was read, else the pace over every book. Counts ended sessions only.
    #[must_use]
    pub fn pace(&self, path: &str) -> Option<Pace> {
        self.history.book(path).and_then(BookRead::pace).or_else(|| self.history.pace())
    }

    /// Notes about how many pages the open book has left. It's kept with
    /// the session, so call it before the session ends.
    pub fn set_pages_left(&mut self, pages: Option<u32>) {
        if let Some(open) = &mut self.open {
            open.session.pages_left = pages;
        }
    }

    /// How many books are marked finished.
    #[must_use]
    pub fn finished(&self) -> usize {
        self.history.books.iter().filter(|b| b.finished).count()
    }

    /// Book details marked the book at `path` finished, or unread.
    pub fn set_finished(&mut self, path: &str, finished: bool, storage: &mut impl Storage) {
        if self.history.set_finished(path, finished) {
            self.unsaved = true;
            self.save(storage);
        }
    }

    /// The daily goal in minutes; 0 is none.
    #[must_use]
    pub fn goal_min(&self) -> u16 {
        self.history.goal_min
    }

    /// Sets the daily goal; 0 is none.
    pub fn set_goal(&mut self, minutes: u16, storage: &mut impl Storage) {
        if self.history.goal_min != minutes {
            self.history.goal_min = minutes;
            self.unsaved = true;
            self.save(storage);
        }
    }
}
