//! What Reading Stats keeps on the card (see `stats`).

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{Day, Pace, Timestamp};
use crate::storage::{Storage, StorageError};

const HISTORY: &str = "/.kinda/stats/history.json";
/// Where a history that doesn't parse is set aside.
const DAMAGED: &str = "/.kinda/stats/history.bad.json";
const SESSION: &str = "/.kinda/stats/session.json";

/// Three years of days with reading, about 20 KB. When full, the oldest day
/// goes: the screens look back 18 weeks, and a streak ends there.
pub(super) const MAX_DAYS: usize = 1100;
/// When full, the book read longest ago goes; its minutes stay in the total.
pub(super) const MAX_BOOKS: usize = 500;
/// Far over a full history (500 books of about 200 bytes, and the days), so
/// a bigger file is damaged.
const MAX_HISTORY_BYTES: u64 = 2 << 20;
/// A session is one path and a few numbers.
const MAX_SESSION_BYTES: u64 = 8 << 10;

/// Reads the file at `path`: `None` when it's missing.
fn read(storage: &mut impl Storage, path: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, StorageError> {
    let read = match storage.size(path) {
        Ok(size) if size > max_bytes => Err(StorageError::TooBig),
        Ok(_) => storage.read(path),
        Err(e) => Err(e),
    };
    match read {
        Ok(data) => Ok(Some(data)),
        Err(StorageError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

fn write(storage: &mut impl Storage, path: &str, value: &impl Serialize) -> Result<(), StorageError> {
    let json = serde_json::to_vec(value).map_err(|_| StorageError::Io)?;
    storage.write(path, &json)
}

/// One reading session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Session {
    /// One more than the session before it.
    pub id: u32,
    /// The book's path.
    pub book: String,
    /// The day it started on; `None` while the clock isn't set.
    pub day: Option<u64>,
    pub seconds: u64,
    pub pages: u32,
    /// About how many pages the book has left, when known.
    #[serde(default)]
    pub pages_left: Option<u32>,
}

impl Session {
    /// Whole minutes, rounded down.
    pub fn minutes(&self) -> u32 {
        u32::try_from(self.seconds / Timestamp::MINUTE).unwrap_or(u32::MAX)
    }

    /// The session on the card. A damaged file is none: it held one session.
    pub fn load(storage: &mut impl Storage) -> Result<Option<Self>, StorageError> {
        match read(storage, SESSION, MAX_SESSION_BYTES) {
            Ok(data) => Ok(data.and_then(|data| serde_json::from_slice(&data).ok())),
            Err(StorageError::TooBig) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, storage: &mut impl Storage) -> Result<(), StorageError> {
        write(storage, SESSION, self)
    }
}

/// A day's reading, as `[day, minutes, pages]` in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct DayRead(u64, u32, u32);

/// One book's reading, all time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookRead {
    /// The book's path on the card.
    pub path: String,
    pub minutes: u32,
    pub sessions: u32,
    pub pages: u32,
    /// The pages of sessions with minutes: a pace needs both, and a session
    /// without a clock has only pages.
    timed_pages: u32,
    /// About how many pages were left when it was last closed.
    #[serde(default)]
    pages_left: Option<u32>,
    /// Marked finished in book details.
    #[serde(default)]
    pub finished: bool,
    /// The id of its last session, which orders books even without a clock.
    pub(super) last_session: u32,
}

impl BookRead {
    /// How fast the book is read, once enough of it was.
    #[must_use]
    pub fn pace(&self) -> Option<Pace> {
        Pace::new(self.minutes, self.timed_pages)
    }

    /// About how many minutes the rest of the book takes.
    #[must_use]
    pub fn minutes_left(&self) -> Option<u32> {
        Some(self.pace()?.minutes_for(self.pages_left?))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct History {
    /// The id of the last session in here.
    pub last_session: u32,
    /// Minutes read in all.
    pub minutes: u64,
    /// The daily goal; 0 is none.
    pub goal_min: u16,
    /// Days with reading, oldest first. At most `MAX_DAYS`.
    days: Vec<DayRead>,
    /// At most `MAX_BOOKS`, in no order.
    pub books: Vec<BookRead>,
}

impl History {
    /// The history on the card, empty when there is none. A damaged one is
    /// copied aside first, because the next save replaces it.
    pub fn load(storage: &mut impl Storage) -> Result<Self, StorageError> {
        let Some(data) = read(storage, HISTORY, MAX_HISTORY_BYTES)? else { return Ok(Self::default()) };
        let Ok(mut history) = serde_json::from_slice::<Self>(&data) else {
            storage.write(DAMAGED, &data)?;
            return Ok(Self::default());
        };
        // `day` searches, so a hand edit mustn't leave the days unsorted.
        history.days.sort_unstable_by_key(|d| d.0);
        history.days.dedup_by_key(|d| d.0);
        history.trim();
        Ok(history)
    }

    pub fn save(&self, storage: &mut impl Storage) -> Result<(), StorageError> {
        write(storage, HISTORY, self)
    }

    /// Adds an ended session.
    pub fn add(&mut self, session: Session) {
        let (minutes, pages) = (session.minutes(), session.pages);
        self.last_session = session.id;
        self.minutes = self.minutes.saturating_add(u64::from(minutes));
        if let Some(day) = session.day {
            match self.days.binary_search_by_key(&day, |d| d.0) {
                Ok(i) => {
                    if let Some(d) = self.days.get_mut(i) {
                        *d = DayRead(day, d.1.saturating_add(minutes), d.2.saturating_add(pages));
                    }
                }
                Err(i) => self.days.insert(i, DayRead(day, minutes, pages)),
            }
        }
        let book = self.entry(session.book);
        book.minutes = book.minutes.saturating_add(minutes);
        book.sessions = book.sessions.saturating_add(1);
        book.pages = book.pages.saturating_add(pages);
        if minutes > 0 {
            book.timed_pages = book.timed_pages.saturating_add(pages);
        }
        book.last_session = session.id;
        book.pages_left = session.pages_left.or(book.pages_left);
        self.trim();
    }

    /// Marks the book finished, or unread: then its place is forgotten, and
    /// with it how much is left. Returns whether anything changed.
    pub fn set_finished(&mut self, path: &str, finished: bool) -> bool {
        let left = self.books.iter_mut().find(|b| b.path == path && !finished).and_then(|b| b.pages_left.take());
        if self.book(path).is_some_and(|b| b.finished) == finished {
            return left.is_some();
        }
        let last = self.last_session;
        let book = self.entry(String::from(path));
        book.finished = finished;
        // A book never read here still counts as finished; it's as recent as
        // the last session, so `trim` keeps it.
        book.last_session = book.last_session.max(last);
        self.trim();
        true
    }

    pub fn day(&self, day: u64) -> Day {
        let found = self.days.binary_search_by_key(&day, |d| d.0).ok().and_then(|i| self.days.get(i));
        found.map_or(Day::default(), |d| Day { minutes: d.1, pages: d.2 })
    }

    pub fn book(&self, path: &str) -> Option<&BookRead> {
        self.books.iter().find(|b| b.path == path)
    }

    /// The book at `path`, added when it's new.
    fn entry(&mut self, path: String) -> &mut BookRead {
        let i = self.books.iter().position(|b| b.path == path).unwrap_or_else(|| {
            self.books.push(BookRead { path, minutes: 0, sessions: 0, pages: 0, timed_pages: 0, pages_left: None, finished: false, last_session: 0 });
            self.books.len() - 1
        });
        // Just found or pushed: `i` is in range.
        &mut self.books[i]
    }

    /// The pace over every book.
    pub fn pace(&self) -> Option<Pace> {
        let (minutes, pages) = self.books.iter().fold((0u32, 0u32), |(m, p), b| (m.saturating_add(b.minutes), p.saturating_add(b.timed_pages)));
        Pace::new(minutes, pages)
    }

    fn trim(&mut self) {
        let extra = self.days.len().saturating_sub(MAX_DAYS);
        self.days.drain(..extra);
        if self.books.len() > MAX_BOOKS {
            self.books.sort_unstable_by_key(|b| core::cmp::Reverse(b.last_session));
            self.books.truncate(MAX_BOOKS);
        }
    }

    /// Numbers the sessions from 1 again, keeping the books in order. An old
    /// `session.json` could then count twice, if its number comes up before
    /// the next session is written: accepted, for a file already damaged.
    pub fn renumber(&mut self) {
        self.books.sort_unstable_by_key(|b| b.last_session);
        self.last_session = 0;
        for book in &mut self.books {
            self.last_session += 1; // At most `MAX_BOOKS`.
            book.last_session = self.last_session;
        }
    }
}
