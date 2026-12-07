//! Exercise 3: Reading Stats. **This file is yours.**
//!
//! Turn the reader's events (book opened, page turned, book closed, going
//! to sleep) into reading sessions, keep them on the card as JSON under
//! `/.kinda/stats/`, and answer the questions the stats screen asks: today,
//! the last 7 days, the streak, and per book.
//!
//! The events and the answers' types are in `io.rs`. What "done" means is in
//! `tests.rs`: run them with `cargo test -p kinda-ui stats -- --ignored` and
//! remove each `#[ignore]` as a test starts passing. When all pass, set
//! `IMPLEMENTED` to `true`: the UI then creates a `Tracker` at start and
//! sends it every event.
//!
//! Things to decide (see the exercises note): who owns the open session,
//! what you store and what you only compute, and when to write to the card.
//! The device powers off hard, so a session cut by a power loss must lose
//! at most a few minutes.
//!
//! You may change everything in this file except the public signatures the
//! UI and the tests call. JSON goes through `serde` and `serde_json`, which
//! `kinda-ui` already depends on, and files through `Storage`.

mod io;
#[cfg(test)]
mod tests;

pub use io::*;

use crate::storage::{Storage, StorageError};

/// Set to `true` when your tracker works. Until then the UI doesn't create
/// one, so no `todo!()` runs.
pub const IMPLEMENTED: bool = false;

/// Your reading history and the open session, if any.
pub struct Tracker {}

impl Tracker {
    /// The history saved on the card; an empty one when there is none yet
    /// (no stats files). An error when the card can't be read: the UI then
    /// tries again later instead of starting empty and saving over the real
    /// history.
    pub fn load(storage: &mut impl Storage) -> Result<Self, StorageError> {
        let _ = storage;
        todo!("exercise 3: load the history")
    }

    /// Takes one event from the reader, and saves what needs saving.
    pub fn record(&mut self, event: Event<'_>, storage: &mut impl Storage) {
        let _ = (event, storage);
        todo!("exercise 3: record an event")
    }

    /// Minutes read and pages turned on the day of `now`.
    pub fn today(&self, now: Timestamp) -> Day {
        let _ = now;
        todo!("exercise 3: today")
    }

    /// Minutes read on each of the 7 days ending on the day of `now`,
    /// oldest first.
    pub fn week(&self, now: Timestamp) -> [u32; 7] {
        let _ = now;
        todo!("exercise 3: the last 7 days")
    }

    /// Days in a row with any reading, ending today, or yesterday if
    /// there's no reading today yet.
    pub fn streak(&self, now: Timestamp) -> u32 {
        let _ = now;
        todo!("exercise 3: the streak")
    }

    /// Totals for the book at `path`, if it was ever read.
    pub fn book(&self, path: &str) -> Option<BookTotals> {
        let _ = path;
        todo!("exercise 3: per book")
    }
}
