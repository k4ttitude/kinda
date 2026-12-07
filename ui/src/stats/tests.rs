//! What "done" means for exercise 3. Claude's file: these tests define the
//! behavior. They are `#[ignore]`d so the workspace stays green; run them with
//! `cargo test -p kinda-ui stats -- --ignored` and remove each `#[ignore]`
//! once its test passes.
//!
//! Rules the tests check:
//! - Reading time runs from `Opened` to `Closed` or `Sleeping`, counted in
//!   whole minutes (rounded down) per session.
//! - Pages count forward turns only.
//! - Events without a time count pages, not minutes.
//! - A session belongs to the day it started on.
//! - Everything survives `Tracker::load` from the same card, and a session
//!   cut by a power loss (no `Closed`, no `Sleeping`) loses at most 5 minutes
//!   counted up to its last page turn.
//! - `load` fails when the card can't be read, and succeeds with an empty
//!   history on a card without stats.

use super::*;
use crate::storage::{MemStorage, NoCard};

/// 2026-12-07 09:00, local.
const MONDAY_9AM: Timestamp = Timestamp(days_since_2000(2026, 12, 7) * Timestamp::DAY + 9 * 3600);

/// Days from 2000-01-01 to the date, for the test clock.
const fn days_since_2000(year: u64, month: u64, day: u64) -> u64 {
    let mut days = 0;
    let mut y = 2000;
    while y < year {
        days += if is_leap(y) { 366 } else { 365 };
        y += 1;
    }
    let lengths = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let leap = is_leap(year);
    let mut m = 1;
    while m < month {
        days += lengths[(m - 1) as usize] + if m == 2 && leap { 1 } else { 0 };
        m += 1;
    }
    days + day - 1
}

const fn is_leap(y: u64) -> bool {
    y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400))
}

const DUNE: &str = "/Dune/Dune.epub";
const KIEU: &str = "/Truyện Kiều.txt";

/// A session of `minutes` with `pages` forward turns spread over it.
fn session(t: &mut Tracker, s: &mut MemStorage, book: &str, start: Timestamp, minutes: u64, pages: u64) {
    t.record(Event::Opened { book, at: Some(start) }, s);
    for i in 0..pages {
        let at = start.plus_minutes((i + 1) * minutes / (pages + 1));
        t.record(Event::PageTurned { book, at: Some(at), forward: true }, s);
    }
    t.record(Event::Closed { book, at: Some(start.plus_minutes(minutes)) }, s);
}

#[test]
#[ignore = "exercise 3"]
fn a_session_counts_minutes_and_pages() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    session(&mut t, &mut s, DUNE, MONDAY_9AM, 30, 12);
    assert_eq!(t.today(MONDAY_9AM.plus_minutes(60)), Day { minutes: 30, pages: 12 });
    assert_eq!(t.book(DUNE), Some(BookTotals { minutes: 30, sessions: 1, pages: 12 }));
    assert_eq!(t.book(KIEU), None);
}

#[test]
#[ignore = "exercise 3"]
fn turning_back_is_not_a_page_read() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    t.record(Event::Opened { book: DUNE, at: Some(MONDAY_9AM) }, &mut s);
    t.record(Event::PageTurned { book: DUNE, at: Some(MONDAY_9AM.plus_minutes(1)), forward: true }, &mut s);
    t.record(Event::PageTurned { book: DUNE, at: Some(MONDAY_9AM.plus_minutes(2)), forward: false }, &mut s);
    t.record(Event::Closed { book: DUNE, at: Some(MONDAY_9AM.plus_minutes(3)) }, &mut s);
    assert_eq!(t.today(MONDAY_9AM).pages, 1);
}

#[test]
#[ignore = "exercise 3"]
fn sessions_add_up_per_day_and_per_book() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    session(&mut t, &mut s, DUNE, MONDAY_9AM, 20, 5);
    session(&mut t, &mut s, KIEU, MONDAY_9AM.plus_minutes(120), 15, 4);
    session(&mut t, &mut s, DUNE, MONDAY_9AM.plus_minutes(300), 10, 3);
    assert_eq!(t.today(MONDAY_9AM), Day { minutes: 45, pages: 12 });
    assert_eq!(t.book(DUNE), Some(BookTotals { minutes: 30, sessions: 2, pages: 8 }));
    assert_eq!(t.book(KIEU), Some(BookTotals { minutes: 15, sessions: 1, pages: 4 }));
    // Tomorrow starts at zero.
    let tuesday = Timestamp(MONDAY_9AM.0 + Timestamp::DAY);
    assert_eq!(t.today(tuesday), Day::default());
}

#[test]
#[ignore = "exercise 3"]
fn the_week_is_seven_days_ending_today() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    for (days_ago, minutes) in [(8, 50), (6, 10), (3, 25), (0, 40)] {
        session(&mut t, &mut s, DUNE, Timestamp(MONDAY_9AM.0 - days_ago * Timestamp::DAY), minutes, 2);
    }
    // Eight days ago is outside the week.
    assert_eq!(t.week(MONDAY_9AM), [10, 0, 0, 25, 0, 0, 40]);
}

#[test]
#[ignore = "exercise 3"]
fn the_streak_counts_days_in_a_row() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    assert_eq!(t.streak(MONDAY_9AM), 0);
    for days_ago in [5, 3, 2, 1] {
        session(&mut t, &mut s, DUNE, Timestamp(MONDAY_9AM.0 - days_ago * Timestamp::DAY), 10, 2);
    }
    // Nothing yet today: the streak still counts up to yesterday.
    assert_eq!(t.streak(MONDAY_9AM), 3);
    session(&mut t, &mut s, DUNE, MONDAY_9AM, 10, 2);
    assert_eq!(t.streak(MONDAY_9AM), 4);
    // Two days without reading break it.
    assert_eq!(t.streak(Timestamp(MONDAY_9AM.0 + 2 * Timestamp::DAY)), 0);
}

#[test]
#[ignore = "exercise 3"]
fn without_a_clock_pages_count_but_minutes_dont() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    t.record(Event::Opened { book: DUNE, at: None }, &mut s);
    for _ in 0..3 {
        t.record(Event::PageTurned { book: DUNE, at: None, forward: true }, &mut s);
    }
    t.record(Event::Closed { book: DUNE, at: None }, &mut s);
    let totals = t.book(DUNE).expect("the book was read");
    assert_eq!((totals.pages, totals.minutes), (3, 0));
}

#[test]
#[ignore = "exercise 3"]
fn sleeping_ends_the_session() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    t.record(Event::Opened { book: DUNE, at: Some(MONDAY_9AM) }, &mut s);
    t.record(Event::Sleeping { at: Some(MONDAY_9AM.plus_minutes(25)) }, &mut s);
    // Waking hours later reopens the book: the night isn't reading time.
    let later = MONDAY_9AM.plus_minutes(600);
    t.record(Event::Opened { book: DUNE, at: Some(later) }, &mut s);
    t.record(Event::Closed { book: DUNE, at: Some(later.plus_minutes(5)) }, &mut s);
    assert_eq!(t.today(MONDAY_9AM).minutes, 30);
    assert_eq!(t.book(DUNE).unwrap().sessions, 2);
}

#[test]
#[ignore = "exercise 3"]
fn history_survives_a_restart() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    session(&mut t, &mut s, DUNE, MONDAY_9AM, 30, 12);
    session(&mut t, &mut s, KIEU, Timestamp(MONDAY_9AM.0 - Timestamp::DAY), 20, 6);
    let again = Tracker::load(&mut s).expect("an empty card loads");
    assert_eq!(again.today(MONDAY_9AM), Day { minutes: 30, pages: 12 });
    assert_eq!(again.book(KIEU), Some(BookTotals { minutes: 20, sessions: 1, pages: 6 }));
    assert_eq!(again.streak(MONDAY_9AM), 2);
    assert!(s.files.keys().all(|p| p.starts_with("/.kinda/stats/")), "files go under /.kinda/stats/");
    assert!(s.files.keys().all(|p| p.ends_with(".json")), "as JSON");
}

#[test]
#[ignore = "exercise 3"]
fn a_power_cut_loses_at_most_five_minutes() {
    let mut s = MemStorage::default();
    {
        let mut t = Tracker::load(&mut s).expect("an empty card loads");
        t.record(Event::Opened { book: DUNE, at: Some(MONDAY_9AM) }, &mut s);
        for minute in 1..=40 {
            t.record(Event::PageTurned { book: DUNE, at: Some(MONDAY_9AM.plus_minutes(minute)), forward: true }, &mut s);
        }
        // The power goes here: no Closed, no Sleeping. What's on the card counts.
    }
    let after = Tracker::load(&mut s).expect("an empty card loads");
    let day = after.today(MONDAY_9AM);
    assert!(day.minutes >= 35, "minutes {}", day.minutes);
    assert!(day.pages >= 35, "pages {}", day.pages);
}

#[test]
#[ignore = "exercise 3"]
fn load_fails_without_a_card_and_starts_empty_on_a_new_one() {
    assert!(Tracker::load(&mut NoCard).is_err(), "no card is not an empty history");
    let mut s = MemStorage::default();
    let t = Tracker::load(&mut s).expect("a card without stats is fine");
    assert_eq!(t.today(MONDAY_9AM), Day::default());
    assert_eq!(t.book(DUNE), None);
}

#[test]
#[ignore = "exercise 3"]
fn opening_another_book_ends_the_first_session() {
    let mut s = MemStorage::default();
    let mut t = Tracker::load(&mut s).expect("an empty card loads");
    t.record(Event::Opened { book: DUNE, at: Some(MONDAY_9AM) }, &mut s);
    // No Closed for Dune: Kiều opens 20 minutes later.
    t.record(Event::Opened { book: KIEU, at: Some(MONDAY_9AM.plus_minutes(20)) }, &mut s);
    t.record(Event::Closed { book: KIEU, at: Some(MONDAY_9AM.plus_minutes(30)) }, &mut s);
    assert_eq!(t.book(DUNE).map(|b| b.minutes), Some(20));
    assert_eq!(t.book(KIEU).map(|b| b.minutes), Some(10));
    assert_eq!(t.today(MONDAY_9AM).minutes, 30);
}
