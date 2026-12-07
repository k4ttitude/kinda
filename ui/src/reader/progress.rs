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
    storage.read(STATE).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// Puts `book` first in the recent list and saves the state.
pub fn opened(storage: &mut impl Storage, book: &str) -> Result<State, StorageError> {
    let mut state = load_state(storage);
    state.recent.retain(|p| p != book);
    state.recent.insert(0, String::from(book));
    state.recent.truncate(RECENT);
    let json = serde_json::to_vec(&state).map_err(|_| StorageError::Io)?;
    storage.write(STATE, &json)?;
    Ok(state)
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
    }

    #[test]
    fn broken_files_read_as_nothing() {
        let mut s = MemStorage::with(&[("/.kinda/state.json", b"{not json")]);
        assert_eq!(load_state(&mut s), State::default());
    }
}
