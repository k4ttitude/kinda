//! The library: every book on the card with its title and author, sorted and
//! filtered by folder for the library screen (`04-library-*.html`).
//!
//! Titles and authors come from each EPUB's package file, which takes a few
//! card reads a book. They're kept in `/.kinda/library.json`, so only new
//! books are read, a few at a time between inputs (`index_step`); until then
//! a book shows its file name.

use alloc::{string::String, vec::Vec};
use core::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::{
    cover::{self, CoverError, Fit},
    gfx::text::Buf,
    reader::{OpenError, epub},
    strings as s,
    stats::Timestamp,
    storage::{self, Storage, StorageError},
};

/// The most books listed. A card with more shows the first this many the
/// walk finds, sorted; at about 150 bytes a book that's 300 KB of index.
pub const MAX_BOOKS: usize = 2000;
const INDEX: &str = "/.kinda/library.json";
/// The longest title or author kept, in bytes; a longer one is cut. Keeps
/// an index of `MAX_BOOKS` under `MAX_INDEX_BYTES`.
const MAX_TEXT: usize = 200;
/// The largest index file read: path, title and author at their caps, and
/// the JSON around them. A bigger one is damaged or not Kinda's; it's
/// ignored and the books are read again.
const MAX_INDEX_BYTES: u64 = (MAX_BOOKS * 1024) as u64;
/// Index steps between saves of what's read so far, so leaving the library
/// or powering off mid-index keeps most of the work.
const SAVE_EVERY_STEPS: u32 = 16;
/// The cover sizes made for every book while indexing (one decode for all),
/// so turning a library page or going home only reads small cached files:
/// a list row's thumbnail, a grid tile, and home's library row.
pub const THUMB: (u16, u16) = (64, 96);
pub const TILE: (u16, u16) = (184, 276);
/// Home's library row covers (`screens::COVER_M`).
pub const ROW_COVER: (u16, u16) = (104, 156);
pub const THUMBS: [(u16, u16, Fit); 3] = [(THUMB.0, THUMB.1, Fit::Crop), (TILE.0, TILE.1, Fit::Crop), (ROW_COVER.0, ROW_COVER.1, Fit::Crop)];
/// The most folders the folder filter lists.
pub const MAX_FOLDERS: usize = 12;
/// Covers in home's library row: books only, or one fewer and the "+N
/// more" tile (`03-home.html`).
pub const ROW_SLOTS: usize = 5;

/// What home's library row shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeRow {
    /// Indexes into the library (for `Library::book`), in row order. At most
    /// `ROW_SLOTS`.
    pub books: Vec<usize>,
    /// The books shown nowhere on home, for the "+N more" tile; 0: no tile.
    pub more: usize,
}

/// One book.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub path: String,
    /// The package's title, or the file name until indexed (or without one).
    pub title: String,
    /// The package's first author; empty if unknown.
    pub author: String,
    /// The file's size in bytes; 0 until indexed.
    pub size: u64,
    /// Its library covers are cached (or it has none).
    #[serde(default)]
    pub thumbs: bool,
}

impl Book {
    fn unindexed(path: String) -> Self {
        Self { title: String::from(storage::stem(&path)), path, author: String::new(), size: 0, thumbs: false }
    }

    /// The folder right under the card's root that holds the book, or ""
    /// for a book at the root.
    pub fn folder(&self) -> &str {
        folder_of(&self.path)
    }

    pub fn is_epub(&self) -> bool {
        self.path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("epub"))
    }
}

/// The top folder of `path`: `/Novels/a/b.epub` is in "Novels".
fn folder_of(path: &str) -> &str {
    let rest = path.trim_start_matches('/');
    rest.split_once('/').map_or("", |(top, _)| top)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sort {
    /// Recently opened first, then the rest by title.
    #[default]
    Recent,
    Title,
    Author,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Recent, Sort::Title, Sort::Author];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    List,
    Grid,
}

impl View {
    /// Books on one page.
    pub const fn per_page(self) -> usize {
        match self {
            View::List => 8,
            View::Grid => 6,
        }
    }
}

/// The books on the card and how the screen shows them.
#[derive(Debug, Default)]
pub struct Library {
    books: Vec<Book>,
    /// Indexes into `books` not read yet, last first (popped from the end).
    pending: Vec<usize>,
    /// How many books needed reading when the scan found them.
    to_index: usize,
    /// Indexes into `books` the screen lists, sorted and filtered.
    shown: Vec<usize>,
    /// Top folders, sorted; `folder` picks one.
    folders: Vec<String>,
    /// Set through `set_sort`, which sorts `shown` again. `pub(crate)` only
    /// because a nav test reads it; code outside this file uses `sort()`.
    pub(crate) sort: Sort,
    /// The folder filter, an index into `folders`; `None` for all folders.
    /// Set through `set_folder`, which filters `shown` again.
    folder: Option<usize>,
    view: View,
    /// Paths most recently opened first, for `Sort::Recent`.
    recent: Vec<String>,
    /// Index steps since the last save.
    steps: u32,
}

impl Library {
    /// Lists the books on the card and takes what the index knows about
    /// them; the rest wait for `index_step`. `recent`: paths most recent first.
    pub fn scan(storage: &mut impl Storage, recent: Vec<String>) -> Result<Self, StorageError> {
        let mut paths = storage.books()?;
        paths.truncate(MAX_BOOKS);
        let mut known = load_index(storage);
        known.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let books: Vec<Book> = paths
            .into_iter()
            .map(|path| match known.binary_search_by(|b| b.path.as_str().cmp(&path)) {
                Ok(i) => known.get_mut(i).map_or_else(|| Book::unindexed(path), core::mem::take),
                Err(_) => Book::unindexed(path),
            })
            .collect();
        let mut pending: Vec<usize> = books.iter().enumerate().filter(|(_, b)| b.size == 0 || !b.thumbs).map(|(i, _)| i).collect();
        pending.reverse();
        let folders = folders(&books);
        let mut library = Self { to_index: pending.len(), books, pending, folders, recent, ..Self::default() };
        library.resort();
        Ok(library)
    }

    /// Reads the next unindexed book: its title and author, then its library
    /// covers. One a step, since a cover decode can take most of a second.
    /// Returns whether the index just finished, so the caller redraws (the
    /// order may change) and the index was saved.
    pub fn index_step(&mut self, storage: &mut impl Storage) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        'book: {
            let Some(i) = self.pending.pop() else { break 'book };
            let Some(book) = self.books.get_mut(i) else { break 'book };
            if book.size == 0 {
                index_book(storage, book);
            }
            // As with the size: a card error tries again at the next scan.
            book.thumbs = match cover::make(storage, &book.path, &THUMBS) {
                Ok(()) | Err(CoverError::NoCover | CoverError::Bad) => true,
                Err(CoverError::Storage(_)) => false,
            };
        }
        self.steps += 1;
        if !self.pending.is_empty() {
            if self.steps.is_multiple_of(SAVE_EVERY_STEPS) {
                save_index(storage, &self.books).unwrap_or(());
            }
            return false;
        }
        self.resort();
        // A failed write reads the books again next boot: slower, not wrong.
        save_index(storage, &self.books).unwrap_or(());
        true
    }

    /// Book `i`'s covers are missing from the cache (evicted, or the book
    /// replaced at the same path): reads it again at the next step.
    pub fn requeue(&mut self, i: usize) {
        let Some(book) = self.books.get_mut(i) else { return };
        if !book.thumbs || self.pending.contains(&i) {
            return;
        }
        book.thumbs = false;
        // The size too: a replaced book gets its new title and cache key.
        book.size = 0;
        // A new run counts from zero ("0 of N", then up).
        if self.pending.is_empty() {
            self.to_index = 0;
        }
        self.pending.push(i);
        self.to_index += 1;
    }

    /// While new books are being read: how many are done, of how many.
    pub fn indexing(&self) -> Option<(usize, usize)> {
        (!self.pending.is_empty()).then(|| (self.to_index - self.pending.len(), self.to_index))
    }

    /// The books opened most recently, first; sorts again.
    pub fn set_recent(&mut self, recent: Vec<String>) {
        if recent != self.recent {
            self.recent = recent;
            self.resort();
        }
    }

    /// How the list is sorted.
    pub const fn sort(&self) -> Sort {
        self.sort
    }

    /// Sorts the list by `sort`.
    pub fn set_sort(&mut self, sort: Sort) {
        self.sort = sort;
        self.resort();
    }

    /// The folder filter, an index into `folders`; `None` for all folders.
    pub const fn folder(&self) -> Option<usize> {
        self.folder
    }

    /// Shows only the books in folder `folder` (an index into `folders`),
    /// or all of them for `None`.
    pub fn set_folder(&mut self, folder: Option<usize>) {
        self.folder = folder;
        self.resort();
    }

    /// How the list shows: rows or a grid of covers.
    pub const fn view(&self) -> View {
        self.view
    }

    /// Shows the list as `view`. Sorts again too, as every library change
    /// did before the setters: mid-index, the order catches up with the
    /// titles read so far.
    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.resort();
    }

    /// Sorts and filters again, after a change of sort, folder or books.
    fn resort(&mut self) {
        let folder = self.folder.and_then(|i| self.folders.get(i)).map(String::as_str);
        let mut shown: Vec<usize> = (0..self.books.len()).filter(|&i| folder.is_none_or(|f| self.books.get(i).is_some_and(|b| b.folder() == f))).collect();
        shown.sort_by(|&a, &b| self.cmp_books(&self.recent, self.sort, a, b));
        self.shown = shown;
    }

    /// How books `a` and `b` (indexes into `books`) compare under `sort`,
    /// with `recent` the paths opened most recently first.
    fn cmp_books(&self, recent: &[String], sort: Sort, a: usize, b: usize) -> Ordering {
        let (Some(x), Some(y)) = (self.books.get(a), self.books.get(b)) else { return Ordering::Equal };
        let rank = |book: &Book| recent.iter().position(|r| *r == book.path).unwrap_or(usize::MAX);
        match sort {
            Sort::Recent => rank(x).cmp(&rank(y)).then_with(|| by_title(x, y)),
            Sort::Title => by_title(x, y),
            Sort::Author => by_author(x, y),
        }
    }

    /// What home's library row shows, besides `current` (the book under
    /// Continue reading): the books in `recent` (paths, most recent first),
    /// then the rest by title, as the library sorts them by default. All of
    /// them when they fit the row's `ROW_SLOTS`; else one slot fewer, and
    /// the tile counts the books left. Takes O(books × slots), with no list
    /// of every book, and leaves the library's own order alone: it's sorted
    /// again only when the library screen opens.
    #[must_use]
    pub fn home_row(&self, recent: &[String], current: Option<&str>) -> HomeRow {
        let skip = current.and_then(|path| self.find(path));
        let candidates = self.books.len() - usize::from(skip.is_some());
        let take = if candidates > ROW_SLOTS { ROW_SLOTS - 1 } else { candidates };
        let mut books: Vec<usize> = Vec::with_capacity(take + 1);
        for i in (0..self.books.len()).filter(|&i| Some(i) != skip) {
            let at = books.partition_point(|&b| self.cmp_books(recent, Sort::Recent, b, i) != Ordering::Greater);
            if at < take {
                books.insert(at, i);
                books.truncate(take);
            }
        }
        HomeRow { more: candidates - books.len(), books }
    }

    /// The books the screen lists, in order: indexes for `book`.
    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// Book `i` (an index from `shown`).
    pub fn book(&self, i: usize) -> Option<&Book> {
        self.books.get(i)
    }

    /// Where `path` is, for opening it from outside the list.
    pub fn find(&self, path: &str) -> Option<usize> {
        self.books.iter().position(|b| b.path == path)
    }

    pub fn len(&self) -> usize {
        self.books.len()
    }

    pub fn is_empty(&self) -> bool {
        self.books.is_empty()
    }

    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    /// How many pages the list has, at least one.
    pub fn pages(&self) -> usize {
        self.shown.len().div_ceil(self.view.per_page()).max(1)
    }

    /// The books on `page`, clamped to the last page.
    pub fn page(&self, page: usize) -> &[usize] {
        let per = self.view.per_page();
        let start = page.min(self.pages() - 1) * per;
        self.shown.get(start..).map_or(&[], |rest| rest.get(..per).unwrap_or(rest))
    }

    /// Drops book `i` (deleted). Indexes after it shift down by one.
    pub fn remove(&mut self, storage: &mut impl Storage, i: usize) {
        if i >= self.books.len() {
            return;
        }
        self.books.remove(i);
        // The filter keeps its folder by name; if it's gone, all folders.
        let picked = self.folder.and_then(|f| self.folders.get(f)).cloned();
        self.folders = folders(&self.books);
        self.folder = picked.and_then(|name| self.folders.iter().position(|f| *f == name));
        self.pending.retain(|&p| p != i);
        for p in &mut self.pending {
            if *p > i {
                *p -= 1;
            }
        }
        self.resort();
        if self.pending.is_empty() {
            save_index(storage, &self.books).unwrap_or(());
        }
    }
}

/// Reads `book`'s size, title and author. A card error leaves size 0: the
/// book keeps its file name now and isn't saved, so the next scan reads it
/// again. A file that isn't a good EPUB keeps its name for good (its size
/// marks it read).
fn index_book(storage: &mut impl Storage, book: &mut Book) {
    let size = match storage.size(&book.path) {
        Ok(size) => size.max(1),
        Err(StorageError::NotFound | StorageError::TooBig) => 1,
        Err(StorageError::NoCard | StorageError::Io) => return,
    };
    if book.is_epub() {
        match epub::info(storage, &book.path) {
            Ok((_, info)) => {
                if !info.title.trim().is_empty() {
                    book.title = cut(info.title.trim());
                }
                book.author = cut(info.author.trim());
            }
            Err(OpenError::Storage(StorageError::NoCard | StorageError::Io)) => return,
            Err(OpenError::Storage(StorageError::NotFound | StorageError::TooBig) | OpenError::Format(_)) => {}
        }
    }
    book.size = size;
}

/// The top folders of `books`, sorted, at most `MAX_FOLDERS`.
fn folders(books: &[Book]) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for book in books {
        let folder = book.folder();
        if !folder.is_empty() && folders.len() < MAX_FOLDERS && !folders.iter().any(|f| f == folder) {
            folders.push(String::from(folder));
        }
    }
    folders.sort_unstable_by(|a, b| cmp_text(a, b));
    folders
}

/// `s`, cut to `MAX_TEXT` bytes on a character boundary.
fn cut(s: &str) -> String {
    let end = s.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&end| end <= MAX_TEXT).last().unwrap_or(0);
    String::from(s.get(..end).unwrap_or(""))
}

/// By title, then path, so books with the same title keep one order.
fn by_title(a: &Book, b: &Book) -> Ordering {
    cmp_text(&a.title, &b.title).then_with(|| a.path.cmp(&b.path))
}

/// By author, then title. No author goes last (false sorts before true), not
/// first.
fn by_author(a: &Book, b: &Book) -> Ordering {
    a.author.is_empty().cmp(&b.author.is_empty()).then_with(|| cmp_text(&a.author, &b.author)).then_with(|| by_title(a, b))
}

/// Compares two titles or names as a reader would: letter case ignored.
fn cmp_text(a: &str, b: &str) -> Ordering {
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
}

/// The books the index file knows; nothing if it's missing or damaged (they
/// are read again, which is slower, not wrong).
fn load_index(storage: &mut impl Storage) -> Vec<Book> {
    if storage.size(INDEX).is_ok_and(|size| size > MAX_INDEX_BYTES) {
        return Vec::new();
    }
    let Ok(data) = storage.read(INDEX) else { return Vec::new() };
    let mut books: Vec<Book> = serde_json::from_slice(&data).unwrap_or_default();
    books.truncate(MAX_BOOKS);
    books
}

/// Saves what's indexed (books read since the scan, and the ones it knew).
fn save_index(storage: &mut impl Storage, books: &[Book]) -> Result<(), StorageError> {
    let indexed: Vec<&Book> = books.iter().filter(|b| b.size > 0).collect();
    let json = serde_json::to_vec(&indexed).map_err(|_| StorageError::Io)?;
    storage.write(INDEX, &json)
}

/// "Today, 14:05", "Yesterday, 09:30" or "3 Dec 2026", for "Last read".
pub fn when(at: Timestamp, now: Option<Timestamp>) -> Buf<24> {
    let mut out = Buf::new();
    let (h, m) = ((at.0 % Timestamp::DAY) / 3600, (at.0 % 3600) / 60);
    // Fits: the longest is "Yesterday, 23:59" or "31 Dec 2099".
    match now.map(|n| n.day().checked_sub(at.day())) {
        Some(Some(0)) => out.write_cut(format_args!("{}, {h:02}:{m:02}", s::TODAY)),
        Some(Some(1)) => out.write_cut(format_args!("{}, {h:02}:{m:02}", s::YESTERDAY)),
        Some(_) | None => {
            let (y, mo, d) = civil(at.day());
            let month = s::MONTHS.get(usize::from(mo).saturating_sub(1)).copied().unwrap_or("");
            out.write_cut(format_args!("{d} {month} {y}"));
        }
    }
    out
}

/// The date of day `days` since 2000-01-01: (year, month 1–12, day 1–31).
/// Howard Hinnant's `civil_from_days`, counted from 1600-03-01 (one 400-year
/// era before 2000-03-01, day 60), so every step stays positive and a leap
/// day comes last in its year.
pub(crate) fn civil(days: u64) -> (u64, u8, u8) {
    const ERA: u64 = 146_097;
    let z = days + ERA - 60;
    let (era, doe) = (z / ERA, z % ERA);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / (ERA - 1)) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    // Fits: 1..=31 and 1..=12.
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
    (1600 + era * 400 + yoe + u64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests;
