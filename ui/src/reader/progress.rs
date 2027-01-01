//! What Kinda remembers on the card, as JSON under `/.kinda/` (hub
//! decision: a reflash loses nothing): the reading position of each book,
//! and which book was open last.

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{Position, engine::Render};
use crate::{
    ruled,
    stats::Timestamp,
    storage::{Storage, StorageError},
};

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
    /// Marked finished in book details (files from before M4 have none).
    #[serde(default)]
    pub finished: bool,
    /// When it was last saved, if the clock was set (`Timestamp` seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<u64>,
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
    /// The dictionary's folder, "" when it's off; the first one on the card
    /// when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub dictionary: Option<String>,
    /// The reader's body size in px; the design's default when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub size: Option<u32>,
    /// Justified (true) or left-aligned text; the design's (justified) when
    /// unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub justify: Option<bool>,
    /// First-line indent in 1/16 em; the design's (1.4 em) when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub indent: Option<i16>,
    /// Space between paragraphs in 1/16 line; the design's (none) when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub paragraph_space: Option<u16>,
    /// Page margins in px: top, bottom, left, right; the design's when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub margins: Option<[u32; 4]>,
    /// The line height in percent of the size; the design's when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub line_height: Option<u32>,
    /// Extra space after each letter in px; none when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub letter_spacing: Option<u8>,
    /// Draw EPUBs in their embedded fonts; off (the reader's font) when
    /// unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub book_fonts: Option<bool>,
    /// Break words with a hyphen at line ends; on when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub hyphenation: Option<bool>,
    /// Anti-aliasing, text weight and hinting; the defaults when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub render: Option<Render>,
    /// Ruled Lines; off, in the design's style, when unset.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub ruled: Option<ruled::Settings>,
}

/// Reads a typography field leniently: a value this firmware can't read
/// (one a newer firmware wrote, or a hand edit) is unset, instead of failing
/// the whole state, which the next save would then write back empty.
fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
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
    format!("/.kinda/progress/{:016x}.json", fnv(book))
}

/// FNV-1a, 64 bits, of `s`: short file names for per-book files.
pub fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

/// The saved place, telling a card error apart: `Ok(None)` for no file or a
/// damaged one, so a caller can write a fresh one without losing a place.
pub fn try_load(storage: &mut impl Storage, book: &str) -> Result<Option<Saved>, StorageError> {
    match storage.read(&progress_path(book)) {
        Ok(data) => Ok(serde_json::from_slice::<Saved>(&data).ok().filter(|s| s.path == book)),
        Err(StorageError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn load(storage: &mut impl Storage, book: &str) -> Option<Saved> {
    let data = storage.read(&progress_path(book)).ok()?;
    serde_json::from_slice::<Saved>(&data).ok().filter(|s| s.path == book)
}

/// Saves where `book` is. `now`: the clock, if set, for "Last read".
pub fn save(storage: &mut impl Storage, book: &str, at: Position, progress: f32, finished: bool, now: Option<Timestamp>) -> Result<(), StorageError> {
    let read_at = now.map(|t| t.0);
    write(storage, &Saved { path: String::from(book), chapter: at.chapter, offset: at.offset, progress, finished, read_at })
}

/// Writes `saved` as its book's progress file.
pub fn write(storage: &mut impl Storage, saved: &Saved) -> Result<(), StorageError> {
    let json = serde_json::to_vec(saved).map_err(|_| StorageError::Io)?;
    storage.write(&progress_path(&saved.path), &json)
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
        save(&mut s, "/a.txt", Position { chapter: 2, offset: 77 }, 0.25, false, Some(Timestamp(90))).unwrap();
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
    fn render_settings_from_a_newer_firmware_keep_the_rest() {
        let json = br#"{"recent":["/a.txt"],"render":{"darkness":70,"hinting":"Wobbly"}}"#;
        let mut s = MemStorage::with(&[("/.kinda/state.json", json)]);
        let state = load_state(&mut s);
        assert_eq!((state.recent.as_slice(), state.render), (&[String::from("/a.txt")][..], None));
        // Missing fields take their defaults; dropped ones (grays16) are ignored.
        let mut s = MemStorage::with(&[("/.kinda/state.json", br#"{"recent":["/a.txt"],"render":{"darkness":70,"grays16":false}}"#)]);
        let state = load_state(&mut s);
        assert_eq!((state.recent.len(), state.render), (1, Some(Render { darkness: 70, ..Render::default() })));
        // Anti-aliasing off (with its darkness) and on are saved and read
        // back next to the rest.
        for antialias in [false, true] {
            let saved = State { recent: alloc::vec![String::from("/a.txt")], render: Some(Render { antialias, darkness: 80, ..Render::default() }), ..State::default() };
            save_state(&mut s, &saved).unwrap();
            assert_eq!(load_state(&mut s), saved);
        }
        // An `antialias` or `darkness` of the wrong shape or past a `u8`:
        // the render is unset, the rest stays.
        let bad_blocks: [&[u8]; 4] = [
            br#"{"recent":["/a.txt"],"render":{"antialias":"yes"}}"#,
            br#"{"recent":["/a.txt"],"render":{"antialias":3}}"#,
            br#"{"recent":["/a.txt"],"render":{"antialias":{"On":50}}}"#,
            br#"{"recent":["/a.txt"],"render":{"darkness":999}}"#,
        ];
        for bad in bad_blocks {
            let state = load_state(&mut MemStorage::with(&[("/.kinda/state.json", bad)]));
            assert_eq!((state.recent.len(), state.render), (1, None));
        }
        // A file cut short in the render block: nothing reads, and nothing
        // panics.
        let mut s = MemStorage::with(&[("/.kinda/state.json", br#"{"recent":["/a.txt"],"render":{"antialias":fal"#)]);
        assert_eq!(load_state(&mut s), State::default());
        // Any typography field of the wrong shape reads as unset, the rest stays.
        let json = br#"{"recent":["/a.txt"],"margins":[1,2,3,4,5],"indent":1.5,"size":"big","line_height":160}"#;
        let mut s = MemStorage::with(&[("/.kinda/state.json", json)]);
        let state = load_state(&mut s);
        assert_eq!((state.recent.len(), state.margins, state.indent, state.size, state.line_height), (1, None, None, None, Some(160)));
    }

    #[test]
    fn broken_files_read_as_nothing() {
        let mut s = MemStorage::with(&[("/.kinda/state.json", b"{not json")]);
        assert_eq!(load_state(&mut s), State::default());
        // A card error isn't an empty state: nothing gets written over it.
        assert_eq!(update_state(&mut crate::storage::NoCard, |s| s.size = Some(40)).err(), Some(StorageError::NoCard));
    }
}
