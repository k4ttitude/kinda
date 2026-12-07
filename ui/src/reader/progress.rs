//! What Kinda remembers on the card, as JSON under `/.kinda/` (hub
//! decision: a reflash loses nothing): the reading position of each book,
//! and which book was open last.

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::Position;
use crate::storage::{Storage, StorageError};

const STATE: &str = "/.kinda/state.json";

/// A book's saved position.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// The book's path, so the file explains itself.
    pub path: String,
    pub chapter: u32,
    /// Byte offset in the chapter's text (see `reader::layout`).
    pub offset: u32,
    /// How far into the book, 0.0 to 1.0, for home and the library.
    pub progress: f32,
}

/// Kinda-wide state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The last book opened, most recent first.
    #[serde(default)]
    pub recent: Vec<String>,
    /// The reader's font family by name; the built-in one when unset or
    /// missing from the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// That family's files in `Face` order, so loading it needn't list
    /// every font on the card.
    #[serde(default, skip_serializing_if = "no_files")]
    pub font_files: [Option<String>; 4],
    /// The reader's body size in px; the design's default when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
}

fn no_files(files: &[Option<String>; 4]) -> bool {
    files.iter().all(Option::is_none)
}

/// How many recent books `State` keeps.
const RECENT: usize = 8;

/// `/.kinda/progress/<hash>.json`, one file per book path. FNV-1a, 64 bits:
/// short names that fit FAT's limits, and collisions are no concern for a
/// few thousand books.
pub fn progress_path(book: &str) -> String {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in book.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    format!("/.kinda/progress/{h:016x}.json")
}

pub fn load(storage: &mut impl Storage, book: &str) -> Option<Saved> {
    let data = storage.read(&progress_path(book)).ok()?;
    serde_json::from_slice::<Saved>(&data).ok().filter(|s| s.path == book)
}

pub fn save(storage: &mut impl Storage, book: &str, at: Position, progress: f32) -> Result<(), StorageError> {
    let saved = Saved { path: String::from(book), chapter: at.chapter, offset: at.offset, progress };
    let json = serde_json::to_vec(&saved).map_err(|_| StorageError::Io)?;
    storage.write(&progress_path(book), &json)
}

pub fn load_state(storage: &mut impl Storage) -> State {
    try_load_state(storage).unwrap_or_default()
}

/// The state, for changing and writing back: a missing or damaged file is
/// the default state, but a card error is an error, so a flaky read can't
/// lead to writing an empty state over the real one.
pub fn try_load_state(storage: &mut impl Storage) -> Result<State, StorageError> {
    match storage.read(STATE) {
        Ok(data) => Ok(serde_json::from_slice(&data).unwrap_or_default()),
        Err(StorageError::NotFound) => Ok(State::default()),
        Err(e) => Err(e),
    }
}

/// Changes the state with `f` and writes it back, unless reading it failed.
pub fn update_state(storage: &mut impl Storage, f: impl FnOnce(&mut State)) -> Result<State, StorageError> {
    let mut state = try_load_state(storage)?;
    f(&mut state);
    save_state(storage, &state)?;
    Ok(state)
}

/// Puts `book` first in the recent list and saves the state.
pub fn opened(storage: &mut impl Storage, book: &str) -> Result<State, StorageError> {
    update_state(storage, |state| {
        state.recent.retain(|p| p != book);
        state.recent.insert(0, String::from(book));
        state.recent.truncate(RECENT);
    })
}

pub fn save_state(storage: &mut impl Storage, state: &State) -> Result<(), StorageError> {
    let json = serde_json::to_vec(state).map_err(|_| StorageError::Io)?;
    storage.write(STATE, &json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    #[test]
    fn progress_round_trips_per_book() {
        let mut s = MemStorage::default();
        save(&mut s, "/a.txt", Position { chapter: 2, offset: 77 }, 0.25).unwrap();
        let saved = load(&mut s, "/a.txt").unwrap();
        assert_eq!((saved.chapter, saved.offset, saved.progress), (2, 77, 0.25));
        assert!(load(&mut s, "/b.txt").is_none());
        assert_ne!(progress_path("/a.txt"), progress_path("/b.txt"));
        assert!(progress_path("/a.txt").starts_with("/.kinda/progress/"));
    }

    #[test]
    fn recent_books_move_to_the_front() {
        let mut s = MemStorage::default();
        opened(&mut s, "/a.txt").unwrap();
        opened(&mut s, "/b.txt").unwrap();
        let state = opened(&mut s, "/a.txt").unwrap();
        assert_eq!(state.recent, ["/a.txt", "/b.txt"]);
        assert_eq!(load_state(&mut s), state);
        // The font and its files survive a round trip; no files, no key.
        let with_font = State { font: Some(String::from("F")), font_files: [Some(String::from("/f.ttf")), None, None, None], ..state.clone() };
        save_state(&mut s, &with_font).unwrap();
        assert_eq!(load_state(&mut s), with_font);
        save_state(&mut s, &state).unwrap();
        assert!(!core::str::from_utf8(&s.files[STATE]).unwrap().contains("font"));
    }

    #[test]
    fn broken_files_read_as_nothing() {
        let mut s = MemStorage::with(&[("/.kinda/state.json", b"{not json")]);
        assert_eq!(load_state(&mut s), State::default());
        // A card error isn't an empty state: nothing gets written over it.
        assert_eq!(update_state(&mut crate::storage::NoCard, |s| s.size = Some(40)).err(), Some(StorageError::NoCard));
    }
}
