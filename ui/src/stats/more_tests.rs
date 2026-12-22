//! What `tests.rs` doesn't cover: damaged files, failing cards, clocks that
//! jump, the limits, and the numbers only the screens need.

use alloc::{format, string::String, vec::Vec};

use super::{
    history::{MAX_BOOKS, MAX_DAYS},
    *,
};
use crate::storage::MemStorage;

const HISTORY: &str = "/.kinda/stats/history.json";
const SESSION: &str = "/.kinda/stats/session.json";
const DAMAGED: &str = "/.kinda/stats/history.bad.json";
const BOOK: &str = "/a.epub";
/// Some day, at 09:00.
const START: Timestamp = Timestamp(9000 * Timestamp::DAY + 9 * Timestamp::HOUR);

fn days_later(days: u64) -> Timestamp {
    Timestamp(START.0 + days * Timestamp::DAY)
}

fn tracker(s: &mut MemStorage) -> Tracker {
    Tracker::load(s).expect("loads")
}

/// Reads `book` for `minutes`, turning `pages` pages at the end.
fn read(t: &mut Tracker, s: &mut MemStorage, book: &str, at: Timestamp, minutes: u64, pages: u32) {
    let end = Some(at.plus_minutes(minutes));
    t.record(Event::Opened { book, at: Some(at) }, s);
    for _ in 0..pages {
        t.record(Event::PageTurned { book, at: end, forward: true }, s);
    }
    t.record(Event::Closed { book, at: end }, s);
}

/// A card whose writes fail while `broken`, counting those that work.
#[derive(Default)]
struct Flaky {
    card: MemStorage,
    broken: bool,
    writes: usize,
}

impl Storage for Flaky {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        self.card.books()
    }
    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        self.card.fonts()
    }
    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        self.card.files(dir, keep, max)
    }
    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        self.card.remove(path)
    }
    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        self.card.size(path)
    }
    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        self.card.read_at(path, offset, buf)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        if self.broken {
            return Err(StorageError::Io);
        }
        self.writes += 1;
        self.card.write(path, data)
    }
}

#[test]
fn a_cut_session_counts_once() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(10)), forward: true }, &mut s);
    let cut = s.files.get(SESSION).expect("saved while open").clone();
    // The power goes. The next start adds the session, also when it's cut
    // again before anything is saved.
    for _ in 0..2 {
        assert_eq!(tracker(&mut s).today(START).minutes, 10);
    }
    // Reading on saves it in the history before its file is used again.
    let mut t = tracker(&mut s);
    read(&mut t, &mut s, BOOK, START.plus_minutes(60), 5, 1);
    assert_eq!(tracker(&mut s).book(BOOK), Some(BookTotals { minutes: 15, sessions: 2, pages: 2 }));
    // The power goes between the two writes: the file still holds a session
    // the history has.
    s.files.insert(String::from(SESSION), cut);
    assert_eq!(tracker(&mut s).book(BOOK), Some(BookTotals { minutes: 15, sessions: 2, pages: 2 }));
}

#[test]
fn a_failed_write_is_tried_again_and_loses_nothing() {
    let mut s = Flaky::default();
    let mut t = Tracker::load(&mut s).expect("loads");
    let turn = |t: &mut Tracker, s: &mut Flaky, minute| t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(minute)), forward: true }, s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    turn(&mut t, &mut s, 10);
    // Cut, and loaded on a card that then stops taking writes: the session
    // is only in its file, so reading on mustn't write over it.
    let mut t = Tracker::load(&mut s).expect("loads");
    s.broken = true;
    t.record(Event::Opened { book: "/b.txt", at: Some(START.plus_minutes(60)) }, &mut s);
    turn(&mut t, &mut s, 70);
    assert_eq!(Tracker::load(&mut s).expect("loads").today(START).minutes, 10);
    s.broken = false;
    t.record(Event::Sleeping { at: Some(START.plus_minutes(75)) }, &mut s);
    let after = Tracker::load(&mut s).expect("loads");
    assert_eq!(after.today(START).pages, 2);
    assert!(after.book(BOOK).is_some());
}

#[test]
fn reading_writes_the_card_every_few_minutes_not_every_page() {
    let mut s = Flaky::default();
    let mut t = Tracker::load(&mut s).expect("loads");
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    for minute in 1..=40 {
        t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(minute)), forward: true }, &mut s);
    }
    assert_eq!(s.writes, 10);
    // Without a clock, by pages.
    t.record(Event::Opened { book: BOOK, at: None }, &mut s);
    s.writes = 0;
    for _ in 0..40 {
        t.record(Event::PageTurned { book: BOOK, at: None, forward: true }, &mut s);
    }
    assert_eq!(s.writes, 2);
}

#[test]
fn a_book_left_open_or_a_clock_set_is_not_reading() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    let turn = |t: &mut Tracker, s: &mut MemStorage, at| t.record(Event::PageTurned { book: BOOK, at: Some(at), forward: true }, s);
    turn(&mut t, &mut s, START.plus_minutes(5));
    // Left open for the day, then set back a year, then read on.
    turn(&mut t, &mut s, START.plus_minutes(600));
    turn(&mut t, &mut s, Timestamp(START.0 - 365 * Timestamp::DAY));
    turn(&mut t, &mut s, Timestamp(START.0 - 365 * Timestamp::DAY + 180));
    assert_eq!(t.today(START), Day { minutes: 8, pages: 4 }, "the day it started on");
}

#[test]
fn a_clock_set_while_reading_starts_the_time_then() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: None }, &mut s);
    t.record(Event::PageTurned { book: BOOK, at: None, forward: true }, &mut s);
    t.record(Event::PageTurned { book: BOOK, at: Some(START), forward: true }, &mut s);
    t.record(Event::Closed { book: BOOK, at: Some(START.plus_minutes(7)) }, &mut s);
    assert_eq!(t.today(START), Day { minutes: 7, pages: 2 });
}

#[test]
fn a_glance_at_a_book_is_not_a_session() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    t.record(Event::Closed { book: BOOK, at: Some(Timestamp(START.0 + 20)) }, &mut s);
    assert_eq!(t.book(BOOK), None);
    assert!(s.files.is_empty(), "nothing to save");
}

#[test]
fn damaged_files_are_set_aside_and_never_panic() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    read(&mut t, &mut s, BOOK, START, 30, 12);
    let good = s.files.get(HISTORY).expect("saved").clone();
    // Every truncation, then garbage.
    let cuts = (0..good.len()).map(|n| good[..n].to_vec());
    let garbage = ["7", "\u{0}\u{0}", r#"{"days":[[1,2]]}"#, r#"{"days":[[-1,2,3]]}"#, r#"{"minutes":"many"}"#, r#"{"books":[{}]}"#].map(|g| g.as_bytes().to_vec());
    for data in cuts.chain(garbage) {
        let mut s = MemStorage::with(&[(HISTORY, &data)]);
        assert_eq!(tracker(&mut s).total_minutes(), 0);
        assert_eq!(s.files.get(DAMAGED), Some(&data), "the damaged file is kept");
        assert_eq!(s.files.get(HISTORY), Some(&data), "and nothing is written over it by loading");
    }
    // If it can't be set aside, the history isn't replaced.
    let mut flaky = Flaky { card: MemStorage::with(&[(HISTORY, b"{")]), broken: true, writes: 0 };
    assert!(Tracker::load(&mut flaky).is_err());
    // A damaged session costs that session only.
    for bad in [&b"{"[..], b"[]", br#"{"id":-1}"#, &[b' '; 9000]] {
        let mut s = MemStorage::with(&[(HISTORY, &good), (SESSION, bad)]);
        assert_eq!(tracker(&mut s).total_minutes(), 30);
    }
}

#[test]
fn an_oversized_history_is_not_read() {
    let big = alloc::vec![b' '; (2 << 20) + 1];
    assert_eq!(Tracker::load(&mut MemStorage::with(&[(HISTORY, &big)])).err(), Some(StorageError::TooBig));
}

#[test]
fn numbers_at_their_limits_dont_overflow() {
    let history = format!(r#"{{"last_session":1,"minutes":{0},"days":[[9000,{1},{1}]],"books":[{{"path":"/a.epub","minutes":{1},"sessions":{1},"pages":{1},"timed_pages":{1},"last_session":1}}]}}"#, u64::MAX, u32::MAX);
    let session = format!(r#"{{"id":2,"book":"/a.epub","day":9000,"seconds":{0},"pages":{1}}}"#, u64::MAX, u32::MAX);
    let mut s = MemStorage::with(&[(HISTORY, history.as_bytes()), (SESSION, session.as_bytes())]);
    let mut t = tracker(&mut s);
    assert_eq!(t.today(START), Day { minutes: u32::MAX, pages: u32::MAX });
    read(&mut t, &mut s, BOOK, START, 30, 2);
    let pace = t.pace(BOOK).expect("read enough");
    assert_eq!((pace.pages_per_hour(), pace.minutes_for(u32::MAX)), (60, u32::MAX));
    assert_eq!(t.week(Timestamp(0)), [0; 7]);
    assert_eq!(t.streak(Timestamp(0)), 0);
}

#[test]
fn a_full_history_drops_the_oldest_and_keeps_the_total() {
    let mut s = MemStorage::default();
    let days: Vec<String> = (0..MAX_DAYS).map(|d| format!("[{d},1,1]")).collect();
    let books: Vec<String> = (0..MAX_BOOKS).map(|b| format!(r#"{{"path":"/{b}.txt","minutes":1,"sessions":1,"pages":1,"timed_pages":1,"last_session":{b}}}"#)).collect();
    let json = format!(r#"{{"last_session":{MAX_BOOKS},"minutes":{MAX_DAYS},"days":[{}],"books":[{}]}}"#, days.join(","), books.join(","));
    s.files.insert(String::from(HISTORY), json.into_bytes());
    let mut t = tracker(&mut s);
    read(&mut t, &mut s, BOOK, START, 10, 1);
    assert_eq!((t.day(0), t.day(1).minutes, t.today(START).minutes), (Day::default(), 1, 10));
    assert_eq!((t.book("/0.txt"), t.book("/1.txt").is_some(), t.books().len()), (None, true, MAX_BOOKS));
    assert_eq!(t.total_minutes(), MAX_DAYS as u64 + 10);
    assert_eq!(tracker(&mut s).total_minutes(), MAX_DAYS as u64 + 10);
}

#[test]
fn the_open_session_counts_in_today_and_the_total() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(3)), forward: true }, &mut s);
    assert_eq!((t.today(START), t.total_minutes(), t.streak(START)), (Day { minutes: 3, pages: 1 }, 3, 1));
}

#[test]
fn books_come_last_read_first_with_their_pace() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    read(&mut t, &mut s, "/slow.txt", START, 60, 30);
    read(&mut t, &mut s, "/new.txt", days_later(1), 4, 3);
    // Pages without a clock don't make the book look faster.
    t.record(Event::Opened { book: "/slow.txt", at: None }, &mut s);
    t.record(Event::PageTurned { book: "/slow.txt", at: None, forward: true }, &mut s);
    t.record(Event::Closed { book: "/slow.txt", at: None }, &mut s);
    let t = tracker(&mut s);
    assert_eq!(t.books().iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["/slow.txt", "/new.txt"]);
    let pace = t.pace("/slow.txt").expect("read enough");
    assert_eq!((pace.pages_per_hour(), pace.minutes_for(0), pace.minutes_for(1), pace.minutes_for(10)), (30, 0, 2, 20));
    // Too little of the new book to tell: the pace over both, 33 pages in 64 min.
    assert_eq!(t.pace("/new.txt").map(Pace::pages_per_hour), Some(30));
    assert_eq!(tracker(&mut MemStorage::default()).pace("/slow.txt"), None);
}

#[test]
fn time_left_comes_from_the_pages_left_and_the_pace() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    for minute in 1..=20 {
        t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(minute)), forward: true }, &mut s);
    }
    t.set_pages_left(Some(90));
    t.record(Event::Sleeping { at: Some(START.plus_minutes(20)) }, &mut s);
    // A session that doesn't know keeps the last number.
    read(&mut t, &mut s, BOOK, days_later(1), 10, 10);
    assert_eq!(tracker(&mut s).books()[0].minutes_left(), Some(90));
}

#[test]
fn finished_books_and_the_goal_are_saved() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    read(&mut t, &mut s, BOOK, START, 30, 10);
    t.set_finished(BOOK, true, &mut s);
    t.set_finished("/never-read-here.txt", true, &mut s);
    t.set_goal(30, &mut s);
    let mut t = tracker(&mut s);
    assert_eq!((t.finished(), t.books().len(), t.goal_min()), (2, 1, 30));
    t.set_finished(BOOK, false, &mut s);
    assert_eq!(tracker(&mut s).finished(), 1);
}

#[test]
fn a_book_marked_unread_has_no_time_left() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    for minute in 1..=20 {
        t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(minute)), forward: true }, &mut s);
    }
    t.set_pages_left(Some(90));
    t.record(Event::Closed { book: BOOK, at: Some(START.plus_minutes(20)) }, &mut s);
    assert_eq!(t.books()[0].minutes_left(), Some(90));
    // It was never finished: only its place goes.
    t.set_finished(BOOK, false, &mut s);
    let t = tracker(&mut s);
    assert_eq!((t.books()[0].minutes_left(), t.books()[0].minutes), (None, 20));
}

#[test]
fn a_cut_session_survives_a_lost_or_damaged_history() {
    let session = br#"{"id":57,"book":"/a.epub","day":9000,"seconds":660,"pages":8}"#;
    for history in [None, Some(&b"{\"last_ses"[..])] {
        let mut s = MemStorage::with(&[(SESSION, session)]);
        if let Some(data) = history {
            s.files.insert(String::from(HISTORY), data.to_vec());
        }
        let mut t = tracker(&mut s);
        assert_eq!(t.today(START), Day { minutes: 11, pages: 8 });
        // Once saved, it's the history's: it doesn't count again.
        t.set_goal(30, &mut s);
        assert_eq!(tracker(&mut s).total_minutes(), 11);
    }
}

#[test]
fn session_numbers_that_ran_out_start_again() {
    let book = |path: &str, last: u32| format!(r#"{{"path":"{path}","minutes":10,"sessions":1,"pages":1,"timed_pages":1,"last_session":{last}}}"#);
    let history = format!(r#"{{"last_session":{0},"minutes":20,"books":[{1},{2}]}}"#, u32::MAX, book("/new.txt", u32::MAX), book("/old.txt", 7));
    let mut s = MemStorage::with(&[(HISTORY, history.as_bytes())]);
    let mut t = tracker(&mut s);
    assert_eq!(t.books().iter().map(|b| b.path.as_str()).collect::<Vec<_>>(), ["/new.txt", "/old.txt"]);
    // A session cut by the power counts again, once.
    t.record(Event::Opened { book: BOOK, at: Some(START) }, &mut s);
    t.record(Event::PageTurned { book: BOOK, at: Some(START.plus_minutes(10)), forward: true }, &mut s);
    assert_eq!(tracker(&mut s).total_minutes(), 30);
    let mut t = tracker(&mut s);
    t.record(Event::Sleeping { at: None }, &mut s);
    assert_eq!(tracker(&mut s).total_minutes(), 30);
}

#[test]
fn active_days_count_the_days_asked_for() {
    let mut s = MemStorage::default();
    let mut t = tracker(&mut s);
    for day in [0, 2, 3, 40] {
        read(&mut t, &mut s, BOOK, days_later(day), 10, 1);
    }
    assert_eq!(t.active_days(START.day(), START.day() + 30), 3);
}
