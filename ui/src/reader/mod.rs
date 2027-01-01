//! The reader: opens a book, lays out the open chapter, turns pages across
//! chapters, and remembers where you are.
//!
//! - `doc`: a chapter as blocks of styled runs, which every format parses into.
//! - `txt`: plain text books.
//! - `epub`: EPUB 2 and 3, with `zip`, `xml` and `css` under it.
//! - `engine`: the text engine trait and the runtime font engine behind it.
//! - `layout`: line breaking and pagination.
//! - `progress`: saved positions and the recent books, as JSON on the card.

mod css;
pub mod doc;
mod embed;
mod hyphen;
pub mod engine;
pub mod epub;
pub mod layout;
pub(crate) mod nfc;
pub mod progress;
mod spacing;
pub mod txt;
mod word;
mod xpointer;
pub(crate) mod xml;
pub(crate) mod zip;

pub use word::{Held, Marks, Room};

use alloc::{boxed::Box, rc::Rc, string::String, vec, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use self::{
    doc::{Doc, DocBuilder, Face},
    engine::{BookFace, FontEngine},
    epub::Epub,
    layout::{Layout, LineBox, Settings},
    txt::Txt,
};
use crate::{
    SCREEN_SIZE,
    stats::Timestamp,
    storage::{self, Storage, StorageError},
};

/// Bytes of book per stable page number, which stays put at any font size
/// (KOReader uses a similar idea). About one page at the default size:
/// Dune averages 770 bytes a page, the Vietnamese Tam Thể 1080.
const STABLE_PAGE: u64 = 1024;
/// The largest TXT Kinda opens. The decoded text stays in memory while the
/// book is open, so this leaves the heap room for everything else.
const MAX_TXT: u64 = 4 << 20;

/// From this size on, entering a chapter gets the "Loading" popup, which
/// itself costs 0.36 s. On the device (2026-12-23) ordinary chapters took
/// 0.08 to 0.44 s and one very large one 26 s; nothing between was timed.
/// The largest chapter of seven ordinary books is 108 KB. A long TXT chapter
/// is split just past `txt::MAX_CHAPTER`, so the limit leaves room for a
/// paragraph over that: else every part of it would get the popup.
const BIG_CHAPTER_BYTES: u64 = txt::MAX_CHAPTER as u64 + (32 << 10);
/// From this size on, a text file opens behind the popup: all of it is read
/// and split into chapters. Not measured on the device.
const BIG_TEXT_BYTES: u64 = 512 << 10;
/// From this many bytes of embedded fonts on, a book opens behind the popup
/// while Book fonts is on. On the device about 3 MB of plain font files took
/// 0.41 s. A book's fonts must be unpacked too, which wasn't timed.
const BIG_FONTS_BYTES: u64 = 1 << 20;

/// A place in a book: a chapter and a byte offset in its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub chapter: u32,
    pub offset: u32,
}

/// One entry of a table of contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocEntry {
    pub title: String,
    /// Nesting depth, 0 at the top.
    pub level: u8,
    pub chapter: u32,
    /// Where in the chapter. EPUB entries that point at an element id keep
    /// 0 here; `Reader::toc_offset` has theirs once the chapter is parsed.
    pub offset: u32,
}

/// Why a book didn't open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    Storage(StorageError),
    /// The file isn't a book Kinda can read; says why.
    Format(&'static str),
}

impl From<StorageError> for OpenError {
    fn from(e: StorageError) -> Self {
        OpenError::Storage(e)
    }
}

/// The formats Kinda reads.
#[derive(Debug)]
enum Format {
    Txt(Txt),
    /// Boxed: its stylesheet and font list make it three times a `Txt`.
    Epub(Box<Epub>),
}

/// An open book: its metadata, chapters and contents.
#[derive(Debug)]
pub struct Book {
    pub path: String,
    pub title: String,
    pub author: String,
    format: Format,
    /// Running total of chapter sizes: `weights[i]` is the size of chapters
    /// before `i`; the last entry is the whole book.
    weights: Vec<u64>,
}

impl Book {
    /// Opens a `.txt` or `.epub` file; the extension says which.
    pub fn open(storage: &mut impl Storage, path: &str) -> Result<Self, OpenError> {
        let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
        let stem = String::from(storage::stem(path));
        let (format, title, author) = if ext.eq_ignore_ascii_case("txt") {
            if storage.size(path)? > MAX_TXT {
                return Err(OpenError::Storage(StorageError::TooBig));
            }
            (Format::Txt(Txt::parse(storage.read(path)?)), stem, String::new())
        } else if ext.eq_ignore_ascii_case("epub") {
            let mut epub = Epub::open(storage, path)?;
            let title = if epub.title.is_empty() { stem } else { core::mem::take(&mut epub.title) };
            let author = core::mem::take(&mut epub.author);
            (Format::Epub(Box::new(epub)), title, author)
        } else {
            return Err(OpenError::Format("Kinda reads EPUB and TXT books."));
        };
        let weights = match &format {
            Format::Txt(t) => prefix_sums(t.weights()),
            Format::Epub(e) => prefix_sums(e.weights()),
        };
        Ok(Self { path: String::from(path), title, author, format, weights })
    }

    /// Whether the file is still the one this book was opened from, as far
    /// as its directory (EPUB) or its size and end (TXT) say: the card was
    /// out, and a PC may have replaced it.
    ///
    /// # Errors
    ///
    /// The card's error, `NotFound` if the file is gone.
    pub fn is_unchanged(&self, storage: &mut impl Storage) -> Result<bool, StorageError> {
        match &self.format {
            Format::Txt(t) => t.is_unchanged(storage, &self.path),
            Format::Epub(e) => e.is_unchanged(storage),
        }
    }

    pub fn chapter_count(&self) -> usize {
        match &self.format {
            Format::Txt(t) => t.chapter_count(),
            Format::Epub(e) => e.chapter_count(),
        }
    }

    pub fn toc(&self) -> &[TocEntry] {
        match &self.format {
            Format::Txt(t) => t.toc(),
            Format::Epub(e) => e.toc(),
        }
    }

    /// The element id contents entry `i` points at, if any.
    pub fn toc_anchor(&self, i: usize) -> Option<&str> {
        match &self.format {
            Format::Txt(_) => None,
            Format::Epub(e) => e.anchor(i),
        }
    }

    /// Opens the book at `path` if it can be shown quickly: `Ok(None)` if
    /// it's a big text file (not read then), it may open in a big chapter, or
    /// it has big fonts to load while `book_fonts` is on.
    /// The book is opened again after that, behind the popup: at most the
    /// 0.1 s a whole open of an ordinary book takes.
    ///
    /// # Errors
    ///
    /// Why the book didn't open.
    pub fn open_if_quick(storage: &mut impl Storage, path: &str, book_fonts: bool) -> Result<Option<Self>, OpenError> {
        let is_epub = path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("epub"));
        if !is_epub && storage.size(path)? >= BIG_TEXT_BYTES {
            return Ok(None);
        }
        let book = Self::open(storage, path)?;
        if book_fonts && book.font_file_bytes() >= BIG_FONTS_BYTES {
            return Ok(None);
        }
        let is_big = |chapter| book.chapter_bytes(chapter) >= BIG_CHAPTER_BYTES;
        let slow = match progress::load(storage, path) {
            // `Reader::go_to` clamps a saved place the same way.
            Some(saved) => is_big((saved.chapter as usize).min(book.chapter_count().saturating_sub(1))),
            // It opens at its first text, which may be past a cover page.
            None => (0..book.chapter_count()).any(is_big),
        };
        Ok((!slow).then_some(book))
    }

    /// The size of the embedded fonts `fonts` loads, from the EPUB's
    /// directory: nothing is read.
    fn font_file_bytes(&self) -> u64 {
        match &self.format {
            Format::Txt(_) => 0,
            Format::Epub(e) => e.font_file_bytes(),
        }
    }

    /// The size of chapter `index` in bytes, as `weights` counts it.
    fn chapter_bytes(&self, index: usize) -> u64 {
        let at = |i: usize| self.weights.get(i).copied();
        index.checked_add(1).and_then(at).zip(at(index)).map_or(0, |(end, start)| end.saturating_sub(start))
    }

    pub fn chapter(&self, storage: &mut impl Storage, index: usize) -> Result<Doc, OpenError> {
        match &self.format {
            Format::Txt(t) => Ok(t.chapter(index)),
            Format::Epub(e) => e.chapter(storage, index),
        }
    }

    pub fn is_epub(&self) -> bool {
        matches!(self.format, Format::Epub(_))
    }

    /// The XPointer KOReader has for `at` (see `xpointer`). Parses the
    /// chapter again. `None` for a TXT, as KOReader makes up markup for those,
    /// and for a chapter whose markup is beyond what `Walk` follows.
    pub fn pointer(&self, storage: &mut impl Storage, at: Position) -> Result<Option<String>, OpenError> {
        match &self.format {
            Format::Txt(_) => Ok(None),
            Format::Epub(e) => e.pointer(storage, at),
        }
    }

    /// Where KOReader's `pointer` is in this book, `None` if it can't be
    /// told. Parses that chapter.
    pub fn find_pointer(&self, storage: &mut impl Storage, pointer: &str) -> Result<Option<Position>, OpenError> {
        match &self.format {
            Format::Txt(_) => Ok(None),
            Format::Epub(e) => e.find_pointer(storage, pointer),
        }
    }

    /// The fonts the book embeds and its CSS uses, loaded (`Epub::load_fonts`).
    pub fn fonts(&self, storage: &mut impl Storage) -> Vec<BookFace> {
        match &self.format {
            Format::Txt(_) => Vec::new(),
            Format::Epub(e) => e.load_fonts(storage),
        }
    }

    /// How far into the book `fraction` of chapter `chapter` is, 0.0 to 1.0.
    pub fn progress(&self, chapter: usize, fraction: f32) -> f32 {
        let total = *self.weights.last().unwrap_or(&0);
        if total == 0 {
            return 0.0;
        }
        let before = self.weights.get(chapter).copied().unwrap_or(total);
        let size = self.weights.get(chapter + 1).copied().unwrap_or(total) - before;
        ((before as f32 + size as f32 * fraction) / total as f32).clamp(0.0, 1.0)
    }

    /// The chapter at `progress` (0.0 to 1.0) through the book, and how far
    /// into it.
    pub fn at_progress(&self, progress: f32) -> (usize, f32) {
        let total = *self.weights.last().unwrap_or(&0);
        let target = (progress.clamp(0.0, 1.0) as f64 * total as f64) as u64;
        let chapter = self.weights.partition_point(|&w| w <= target).saturating_sub(1).min(self.chapter_count().saturating_sub(1));
        let before = self.weights[chapter];
        let size = self.weights.get(chapter + 1).copied().unwrap_or(total).saturating_sub(before).max(1);
        (chapter, (target.saturating_sub(before)) as f32 / size as f32)
    }

    /// About how many pages the chapters after `chapter` hold, if it holds
    /// `pages`: by their file sizes. `None` for a chapter too short to
    /// tell, such as a cover.
    pub fn pages_after(&self, chapter: usize, pages: usize) -> Option<u32> {
        pages_after(&self.weights, chapter, pages)
    }

    /// A page number that stays the same at any font size: one page per
    /// `STABLE_PAGE` bytes of the book, from 1. Chapter sizes are file
    /// sizes, which for EPUB include the markup (about half of Penguin's
    /// XHTML), while the offset counts text: numbers run slower inside a
    /// chapter and jump at its start. Good enough for a status bar item;
    /// exact counts would need every chapter parsed once.
    pub fn stable_page(&self, at: Position) -> u32 {
        let before = self.weights.get(at.chapter as usize).copied().unwrap_or(0);
        ((before + u64::from(at.offset)) / STABLE_PAGE) as u32 + 1
    }
}

/// `Book::pages_after`, from the running total of chapter sizes.
fn pages_after(weights: &[u64], chapter: usize, pages: usize) -> Option<u32> {
    const MIN_PAGES: usize = 3;
    let total = *weights.last()?;
    let (start, end) = (*weights.get(chapter)?, *weights.get(chapter.checked_add(1)?)?);
    let (size, rest) = (end.checked_sub(start)?, total.checked_sub(end)?);
    // The last chapter, or only empty ones after this one.
    if rest == 0 {
        return Some(0);
    }
    if pages < MIN_PAGES || size == 0 {
        return None;
    }
    u32::try_from(rest.saturating_mul(u64::try_from(pages).ok()?) / size).ok()
}

fn prefix_sums(sizes: impl Iterator<Item = u32>) -> Vec<u64> {
    let mut sums = Vec::new();
    let mut total = 0u64;
    sums.push(0);
    for s in sizes {
        total += u64::from(s);
        sums.push(total);
    }
    sums
}

/// The open book, laid out at the current chapter.
pub struct Reader {
    book: Book,
    settings: Settings,
    /// Shared with the UI, which keeps it (and its glyph cache) across books.
    engine: Rc<FontEngine>,
    /// The `FontEngine::set_book` token of the book fonts this reader put
    /// in `engine`, if it did.
    fonts: Option<u32>,
    chapter: usize,
    doc: Doc,
    layout: Layout,
    page: usize,
    /// The position changed since it was last saved.
    unsaved: bool,
    /// Marked finished in book details: kept through later saves, so reading
    /// a finished book again doesn't unmark it.
    finished: bool,
    /// Page turns since the last save.
    turns: u32,
    /// Chapters known to have nothing to show (no lines), so turning past
    /// them doesn't parse them again.
    empty: Vec<bool>,
    /// Contents entries' offsets resolved from their anchors, filled in as
    /// their chapters are parsed.
    toc_offsets: Vec<Option<u32>>,
}

/// Where a chapter jump goes.
#[derive(Clone, Copy, Debug)]
enum Jump {
    /// The start of a chapter, in a book without contents.
    Chapter(usize),
    /// A contents entry.
    Toc(usize),
}

/// `Reader::save` writes at most every this many page turns unless forced:
/// each save is a few sector writes on the card. A hard power cut loses at
/// most this many pages.
const SAVE_EVERY: u32 = 10;

impl Reader {
    /// Opens `path` where it was left, and records it as the latest book.
    pub fn open(storage: &mut impl Storage, path: &str, settings: Settings, engine: Rc<FontEngine>) -> Result<Self, OpenError> {
        let book = Book::open(storage, path)?;
        Self::with_book(storage, book, settings, engine)
    }

    /// `open` for a book whose file is open already.
    ///
    /// # Errors
    ///
    /// Why its chapter couldn't be read.
    pub fn with_book(storage: &mut impl Storage, book: Book, settings: Settings, engine: Rc<FontEngine>) -> Result<Self, OpenError> {
        let saved = progress::load(storage, &book.path);
        let at = saved.as_ref().map_or(Position::default(), |s| Position { chapter: s.chapter, offset: s.offset });
        let chapters = book.chapter_count();
        let toc_offsets = vec![None; book.toc().len()];
        let mut reader = Self {
            book,
            settings,
            engine,
            fonts: None,
            chapter: 0,
            doc: Doc::default(),
            layout: Layout::default(),
            page: 0,
            unsaved: false,
            finished: saved.as_ref().is_some_and(|s| s.finished),
            turns: 0,
            empty: vec![false; chapters],
            toc_offsets,
        };
        reader.sync_fonts(storage);
        reader.go_to(storage, at)?;
        // A new book opens at its first text, past a cover page that holds
        // only an image (with or without a description).
        if saved.is_none() && !reader.doc.has_text {
            reader.enter_chapter(storage, true, |doc, _| doc.has_text)?;
        }
        // Opening isn't a jump: nothing to save yet.
        reader.unsaved = false;
        reader.turns = 0;
        #[expect(clippy::let_underscore_must_use, reason = "Not fatal: the book still reads without a recent list.")]
        let _ = progress::opened(storage, &reader.book.path);
        Ok(reader)
    }

    pub fn book(&self) -> &Book {
        &self.book
    }

    /// The text area on screen.
    pub fn area(&self) -> Rectangle {
        self.settings.area(SCREEN_SIZE)
    }

    /// Parses and lays out `chapter`. One that can't be parsed (damaged,
    /// too large) becomes a page saying so, so the rest of the book stays
    /// readable; only card errors fail.
    fn build(&self, storage: &mut impl Storage, chapter: usize) -> Result<(Doc, Layout), OpenError> {
        let doc = match self.book.chapter(storage, chapter) {
            Ok(doc) => doc,
            Err(OpenError::Format(why)) => {
                let mut b = DocBuilder::new();
                b.set_face(Face::Italic);
                b.push_text(why);
                b.finish()
            }
            Err(e) => return Err(e),
        };
        let layout = layout::layout(&doc, &*self.engine, &self.settings, self.area().size);
        Ok((doc, layout))
    }

    /// Makes `chapter`, already built, the open one.
    fn commit(&mut self, chapter: usize, doc: Doc, layout: Layout) {
        for (i, entry) in self.book.toc().iter().enumerate() {
            if entry.chapter as usize == chapter
                && let Some(id) = self.book.toc_anchor(i)
            {
                self.toc_offsets[i] = doc.anchor(id);
            }
        }
        self.empty[chapter] = layout.lines.is_empty();
        self.doc = doc;
        self.layout = layout;
        self.chapter = chapter;
    }

    /// Opens `chapter`. On a card error nothing changes.
    fn load_chapter(&mut self, storage: &mut impl Storage, chapter: usize) -> Result<(), OpenError> {
        if chapter != self.chapter || self.layout.pages.is_empty() {
            let (doc, layout) = self.build(storage, chapter)?;
            self.commit(chapter, doc, layout);
        }
        Ok(())
    }

    /// Shows the page holding `at`.
    pub fn go_to(&mut self, storage: &mut impl Storage, at: Position) -> Result<(), OpenError> {
        let chapter = (at.chapter as usize).min(self.book.chapter_count().saturating_sub(1));
        self.load_chapter(storage, chapter)?;
        self.page = self.layout.page_of(at.offset);
        self.jumped();
        Ok(())
    }

    /// A jump saves at the next `save`, not after `SAVE_EVERY` turns.
    fn jumped(&mut self) {
        self.unsaved = true;
        self.turns = SAVE_EVERY;
    }

    /// Shows the page `progress` (0.0 to 1.0) through the book.
    pub fn go_to_progress(&mut self, storage: &mut impl Storage, progress: f32) -> Result<(), OpenError> {
        let (chapter, fraction) = self.book.at_progress(progress);
        self.load_chapter(storage, chapter)?;
        let pages = self.layout.page_count();
        self.page = ((fraction * pages as f32) as usize).min(pages - 1);
        self.jumped();
        Ok(())
    }

    /// Turns one page forward (`true`) or back, into the next or previous
    /// chapter at its ends. Returns whether the page changed.
    pub fn turn(&mut self, storage: &mut impl Storage, forward: bool) -> Result<bool, OpenError> {
        let moved = if forward {
            if self.page + 1 < self.layout.page_count() {
                self.page += 1;
                true
            } else {
                self.enter_chapter(storage, true, |_, l| !l.lines.is_empty())?
            }
        } else if self.page > 0 {
            self.page -= 1;
            true
        } else {
            self.enter_chapter(storage, false, |_, l| !l.lines.is_empty())?
        };
        self.unsaved |= moved;
        self.turns += u32::from(moved);
        Ok(moved)
    }

    /// Moves to the nearest chapter forward or back that `show` accepts, on
    /// its first or last page. Chapters with nothing to show (a cover image)
    /// are skipped and remembered. The open chapter stays open until another
    /// is ready, so a card error or no such chapter changes nothing.
    fn enter_chapter(
        &mut self,
        storage: &mut impl Storage,
        forward: bool,
        show: impl Fn(&Doc, &Layout) -> bool,
    ) -> Result<bool, OpenError> {
        let mut chapter = self.chapter;
        loop {
            chapter = match (forward, chapter.checked_sub(1)) {
                (true, _) if chapter + 1 < self.book.chapter_count() => chapter + 1,
                (false, Some(prev)) => prev,
                _ => return Ok(false),
            };
            if self.empty[chapter] {
                continue;
            }
            let (doc, layout) = self.build(storage, chapter)?;
            if layout.lines.is_empty() {
                self.empty[chapter] = true;
            }
            if show(&doc, &layout) {
                self.commit(chapter, doc, layout);
                self.page = if forward { 0 } else { self.layout.page_count() - 1 };
                return Ok(true);
            }
        }
    }

    /// Whether showing chapter `chapter` lays out a big one: worth a popup.
    #[must_use]
    pub fn chapter_is_slow(&self, chapter: usize) -> bool {
        // `go_to` clamps the same way.
        let chapter = chapter.min(self.book.chapter_count().saturating_sub(1));
        chapter != self.chapter && self.book.chapter_bytes(chapter) >= BIG_CHAPTER_BYTES
    }

    /// `chapter_is_slow` for the chapter contents entry `i` is in.
    #[must_use]
    pub fn toc_is_slow(&self, i: usize) -> bool {
        self.book.toc().get(i).is_some_and(|e| self.chapter_is_slow(e.chapter as usize))
    }

    /// Whether `turn` enters a big chapter: the next one that isn't known to
    /// be empty. One that turns out empty (a picture, not visited yet) may
    /// hide a big one after it; that turn then shows no popup. Looking
    /// further would show it for chapters the turn never reaches.
    #[must_use]
    pub fn turn_is_slow(&self, forward: bool) -> bool {
        let shows = |c: &usize| !self.empty.get(*c).copied().unwrap_or(false);
        let next = if forward {
            if self.next_in_chapter().is_some() {
                return false;
            }
            (self.chapter.saturating_add(1)..self.book.chapter_count()).find(shows)
        } else {
            if self.page > 0 {
                return false;
            }
            (0..self.chapter).rev().find(shows)
        };
        next.is_some_and(|c| self.chapter_is_slow(c))
    }

    /// Whether `jump_chapter` enters a big chapter.
    #[must_use]
    pub fn jump_is_slow(&self, forward: bool) -> bool {
        match self.jump_target(forward) {
            Some(Jump::Chapter(c)) => self.chapter_is_slow(c),
            Some(Jump::Toc(i)) => self.toc_is_slow(i),
            None => false,
        }
    }

    /// Where the current page starts.
    pub fn position(&self) -> Position {
        Position { chapter: self.chapter as u32, offset: self.layout.page_start(self.page) }
    }

    /// Whether `at` is on the current page.
    pub fn shows(&self, at: Position) -> bool {
        at.chapter as usize == self.chapter && self.layout.page_of(at.offset) == self.page
    }

    /// The page in the chapter (from 0) and the chapter's page count.
    pub fn page_in_chapter(&self) -> (usize, usize) {
        (self.page, self.layout.page_count())
    }

    /// The pages after this one in the chapter, and about how many in the
    /// book (see `Book::pages_after`).
    pub fn pages_left(&self) -> (u32, Option<u32>) {
        let (page, pages) = self.page_in_chapter();
        let chapter = u32::try_from(pages.saturating_sub(page + 1)).unwrap_or(u32::MAX);
        (chapter, self.book.pages_after(self.chapter, pages).map(|rest| rest.saturating_add(chapter)))
    }

    /// The page a forward turn shows, if it stays in this chapter: then the
    /// turn reads nothing from the card and lays nothing out.
    #[must_use]
    pub fn next_in_chapter(&self) -> Option<usize> {
        let next = self.page.checked_add(1)?;
        (next < self.layout.page_count()).then_some(next)
    }

    /// Makes `page` of this chapter the one `draw` and the status bar show,
    /// without counting it as a turn (nothing to save). For drawing a page
    /// ahead of its turn; the caller puts the old page back after.
    pub(crate) fn show_page_in_chapter(&mut self, page: usize) {
        self.page = page.min(self.layout.page_count().saturating_sub(1));
    }

    /// How far into the book the current page ends, 0.0 to 1.0.
    pub fn progress(&self) -> f32 {
        let (page, pages) = self.page_in_chapter();
        self.book.progress(self.chapter, (page + 1) as f32 / pages as f32)
    }

    /// Where contents entry `i` points in its chapter. An entry with an
    /// anchor knows its offset once its chapter has been parsed; before that
    /// it points at the chapter's start.
    pub fn toc_offset(&self, i: usize) -> u32 {
        self.toc_offsets[i].unwrap_or(self.book.toc()[i].offset)
    }

    /// How far into the book contents entry `i` starts, 0.0 to 1.0. Exact
    /// in the open chapter; elsewhere its chapter's start.
    pub fn toc_progress(&self, i: usize) -> f32 {
        let chapter = self.book.toc()[i].chapter as usize;
        let fraction = if chapter == self.chapter && !self.doc.text.is_empty() {
            self.toc_offset(i) as f32 / self.doc.text.len() as f32
        } else {
            0.0
        };
        self.book.progress(chapter, fraction)
    }

    /// The contents entry at `progress` (0.0 to 1.0) through the book, for
    /// go to's percent mode: in the chapter there, the last entry starting
    /// at or before `progress` (entries not resolved yet count as the
    /// chapter's start), or the last entry of an earlier chapter.
    pub fn toc_at_progress(&self, progress: f32) -> Option<usize> {
        let (chapter, _) = self.book.at_progress(progress);
        let toc = self.book.toc();
        let last_before = toc.iter().rposition(|e| (e.chapter as usize) < chapter);
        let in_chapter = (0..toc.len()).filter(|&i| toc[i].chapter as usize == chapter);
        let mut found = None;
        for i in in_chapter {
            if found.is_none() || self.toc_progress(i) <= progress {
                found = Some(i);
            }
        }
        found.or(last_before)
    }

    /// The contents entry the current page is in: the last one starting at
    /// or before the page's end, so a page that opens a chapter shows it.
    /// Assumes the contents list entries in reading order, as books do.
    pub fn toc_index(&self) -> Option<usize> {
        let chapter = self.chapter as u32;
        let end = self.layout.page(self.page).last().map_or(0, |l| l.text.start);
        let toc = self.book.toc();
        (0..toc.len()).rev().find(|&i| {
            let e = &toc[i];
            e.chapter < chapter || (e.chapter == chapter && self.toc_offset(i) <= end)
        })
    }

    /// The title of the contents entry the page is in.
    pub fn chapter_title(&self) -> Option<&str> {
        self.toc_index().map(|i| self.book.toc()[i].title.as_str())
    }

    /// Shows the page where contents entry `i` points.
    pub fn go_to_toc(&mut self, storage: &mut impl Storage, i: usize) -> Result<(), OpenError> {
        let Some(entry) = self.book.toc().get(i) else { return Ok(()) };
        let chapter = entry.chapter;
        self.go_to(storage, Position { chapter, offset: 0 })?;
        let offset = self.toc_offset(i);
        self.page = self.layout.page_of(offset);
        Ok(())
    }

    /// Jumps to the next chapter (`forward`) or back, for a key mapped to
    /// it. Chapters are contents entries, or the book's chapters when it has
    /// no contents, as in go to. Back goes to the start of the chapter the
    /// page is in, and from its first page to the chapter before, as a
    /// music player's back button does. Entries that start on the page
    /// shown are skipped going back ("Part One" and "Chapter 1" often point
    /// at the same place), so back always moves while an earlier entry
    /// exists. Returns whether the page changed: nothing changes past the
    /// first or last chapter.
    pub fn jump_chapter(&mut self, storage: &mut impl Storage, forward: bool) -> Result<bool, OpenError> {
        let before = (self.chapter, self.page);
        match self.jump_target(forward) {
            // `go_to` clamps to the last chapter, so a saturated index is safe.
            Some(Jump::Chapter(c)) => self.go_to(storage, Position { chapter: u32::try_from(c).unwrap_or(u32::MAX), offset: 0 })?,
            Some(Jump::Toc(i)) => self.go_to_toc(storage, i)?,
            None => return Ok(false),
        }
        Ok((self.chapter, self.page) != before)
    }

    /// Where `jump_chapter` goes, `None` past the first or last chapter.
    fn jump_target(&self, forward: bool) -> Option<Jump> {
        let toc_len = self.book.toc().len();
        if toc_len == 0 {
            return match (forward, self.page) {
                (true, _) => Some(self.chapter.saturating_add(1)).filter(|&c| c < self.book.chapter_count()),
                (false, 0) => self.chapter.checked_sub(1),
                (false, _) => Some(self.chapter),
            }
            .map(Jump::Chapter);
        }
        match (forward, self.toc_index()) {
            // Before the first entry (a cover page): the first entry.
            (true, None) => Some(0),
            (true, Some(i)) => Some(i.saturating_add(1)).filter(|&n| n < toc_len),
            (false, None) => None,
            (false, Some(i)) => (0..=i).rev().find(|&j| self.starts_before_page(j)),
        }
        .map(Jump::Toc)
    }

    /// Whether contents entry `i` starts before the page shown: in an
    /// earlier chapter, or on an earlier page of this one.
    fn starts_before_page(&self, i: usize) -> bool {
        self.book.toc().get(i).is_some_and(|e| {
            let chapter = e.chapter as usize;
            chapter < self.chapter || (chapter == self.chapter && self.layout.page_of(self.toc_offset(i)) < self.page)
        })
    }

    /// Saves the position if it changed: every `SAVE_EVERY` turns, after a
    /// jump (`go_to`), or always when `force` (leaving the book, sleep).
    /// `now`: the clock, if set, for the library's "Last read".
    pub fn save(&mut self, storage: &mut impl Storage, force: bool, now: Option<Timestamp>) -> Result<(), StorageError> {
        let due = force || self.turns == 0 || self.turns >= SAVE_EVERY;
        if self.unsaved && due {
            progress::save(storage, &self.book.path, self.position(), self.progress(), self.finished, now)?;
            self.unsaved = false;
            self.turns = 0;
        }
        Ok(())
    }

    /// Whether the book is marked finished.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Book details marked the open book finished (or not) and saved it.
    pub fn set_finished(&mut self, finished: bool) {
        self.finished = finished;
    }

    /// Lays the open chapter out again with new typography, staying on the
    /// page that holds the current page's first character. Loads or drops
    /// the book's fonts if Book fonts changed or the engine is new.
    pub fn restyle(&mut self, storage: &mut impl Storage, settings: Settings, engine: Rc<FontEngine>) {
        let offset = self.layout.page_start(self.page);
        self.settings = settings;
        if !Rc::ptr_eq(&self.engine, &engine) {
            self.set_engine(engine);
        }
        self.sync_fonts(storage);
        self.layout = layout::layout(&self.doc, &*self.engine, &self.settings, self.area().size);
        self.page = self.layout.page_of(offset);
        self.empty[self.chapter] = self.layout.lines.is_empty();
    }

    /// The font family the book is laid out in.
    pub fn family(&self) -> &str {
        self.engine.family()
    }

    /// Swaps the engine without laying out again, to let go of the old
    /// fonts before loading new ones. Call `restyle` before drawing: the new
    /// engine has none of the book's fonts yet.
    pub fn set_engine(&mut self, engine: Rc<FontEngine>) {
        if let Some(token) = self.fonts.take() {
            self.engine.clear_book(token);
        }
        self.engine = engine;
    }

    /// Puts the book's fonts in the engine if Book fonts is on, or takes
    /// them out if it's off. Loading reads every embedded face the CSS uses
    /// at once (up to `epub::BOOK_FONTS_BUDGET`), so a page turn never waits
    /// for the card. Another book's fonts go first, so two books' fonts
    /// never fill the heap at once; if that book's reader is still open (a
    /// book that failed to open didn't replace it), its next `restyle`
    /// loads them again.
    fn sync_fonts(&mut self, storage: &mut impl Storage) {
        let loaded = self.fonts.filter(|&token| self.engine.has_book(token));
        match (self.settings.book_fonts, loaded) {
            (true, None) => {
                self.engine.set_book(Vec::new());
                self.fonts = Some(self.engine.set_book(self.book.fonts(storage)));
            }
            (false, Some(token)) => {
                self.engine.clear_book(token);
                self.fonts = None;
            }
            // Another book's fonts may still be in: the engine is shared.
            (false, None) => {
                self.engine.set_book(Vec::new());
                self.fonts = None;
            }
            (true, Some(_)) => {}
        }
    }

    /// Book fonts is on, but another book's fonts replaced this one's in
    /// the shared engine: the next `restyle` loads them again.
    #[must_use]
    pub fn fonts_lost(&self) -> bool {
        self.settings.book_fonts && !self.fonts.is_some_and(|t| self.engine.has_book(t))
    }

    /// The heap the book's fonts take, in bytes.
    #[must_use]
    pub fn font_bytes(&self) -> usize {
        if self.fonts.is_some_and(|t| self.engine.has_book(t)) { self.engine.book_bytes() } else { 0 }
    }

    /// Draws the page's text (not the status bar).
    pub fn draw<D: DrawTarget<Color = Gray4>>(&self, target: &mut D) -> Result<(), D::Error> {
        layout::draw_page(&self.doc, &self.layout, self.page, &*self.engine, &self.settings, self.area(), target)
    }

    /// The boxes of the page's text lines, for Ruled Lines.
    pub fn line_boxes(&self) -> impl Iterator<Item = LineBox> + '_ {
        self.layout.line_boxes(self.page, self.area())
    }
}

impl Drop for Reader {
    /// The engine outlives the book: its fonts go with the book.
    fn drop(&mut self) {
        if let Some(token) = self.fonts {
            self.engine.clear_book(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;

    use super::*;
    use crate::storage::MemStorage;

    fn engine() -> Rc<FontEngine> {
        Rc::new(FontEngine::builtin())
    }

    fn book_text() -> alloc::string::String {
        let body = "It was a dark and stormy night; the rain fell in torrents, except at occasional intervals. ".repeat(40);
        format!("Chapter 1\n\n{body}\n\nChapter 2\n\n{body}\n\nChapter 3\n\n{body}\n")
    }

    #[test]
    fn turns_pages_across_chapters_and_back() {
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let mut r = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        assert_eq!(r.book().toc().len(), 3);
        let (_, pages) = r.page_in_chapter();
        for _ in 0..pages {
            assert!(r.turn(&mut s, true).unwrap());
        }
        assert_eq!(r.position().chapter, 1);
        assert_eq!(r.page_in_chapter().0, 0);
        assert!(r.turn(&mut s, false).unwrap());
        assert_eq!((r.position().chapter, r.page_in_chapter().0), (0, pages - 1));
        r.go_to(&mut s, Position { chapter: 0, offset: 0 }).unwrap();
        assert!(!r.turn(&mut s, false).unwrap(), "no page before the first");
    }

    /// Two contents entries on one page, as a flattened EPUB contents
    /// gives ("Part Two" and "Chapter 2" at one file's start): back from
    /// there reaches the entry before both, and then the book's start.
    #[test]
    fn previous_chapter_steps_past_entries_on_one_page() {
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let mut r = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        let Format::Txt(t) = &mut r.book.format else { panic!("a TXT book") };
        t.toc_mut().insert(1, TocEntry { title: String::from("Part Two"), level: 0, chapter: 1, offset: 0 });
        r.toc_offsets.insert(1, None);
        r.go_to_toc(&mut s, 2).unwrap();
        assert_eq!((r.position().chapter, r.page_in_chapter().0, r.toc_index()), (1, 0, Some(2)));
        assert!(r.jump_chapter(&mut s, false).unwrap());
        assert_eq!((r.position().chapter, r.page_in_chapter().0), (0, 0));
        assert!(!r.jump_chapter(&mut s, false).unwrap(), "nothing before the first entry");
        // Forward still steps entry by entry and lands on chapter 2's start.
        assert!(r.jump_chapter(&mut s, true).unwrap());
        assert_eq!((r.position().chapter, r.page_in_chapter().0), (1, 0));
    }

    #[test]
    fn restyle_keeps_the_place() {
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let mut r = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        for _ in 0..2 {
            r.turn(&mut s, true).unwrap();
        }
        let at = r.position().offset;
        let pages = r.page_in_chapter().1;
        r.restyle(&mut s, Settings { size: 48, ..Settings::default() }, engine());
        assert!(r.page_in_chapter().1 > pages, "a bigger size makes more pages");
        // The new page holds the old page's first character.
        let start = r.position().offset;
        let (page, _) = r.page_in_chapter();
        let next = r.layout.page_start(page + 1);
        assert!(start <= at && at < next, "{start} <= {at} < {next}");
    }

    #[test]
    fn a_new_letter_spacing_keeps_the_place() {
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let mut r = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        r.turn(&mut s, true).unwrap();
        r.turn(&mut s, true).unwrap();
        let (at, first) = (r.position().offset, r.layout.clone());
        for letter_spacing in [3, 6, 1] {
            r.restyle(&mut s, Settings { letter_spacing, ..Settings::default() }, r.engine.clone());
            assert_ne!(r.layout, first);
            let (page, _) = r.page_in_chapter();
            let (start, next) = (r.position().offset, r.layout.page_start(page + 1));
            assert!(start <= at && at < next, "{letter_spacing}: {start} <= {at} < {next}");
            // What was on top may now be inside the page: go back to it, so
            // the next change starts from the same place.
            r.restyle(&mut s, Settings::default(), r.engine.clone());
            assert_eq!(r.layout, first, "back at 0, every line is back");
            r.go_to(&mut s, Position { chapter: r.position().chapter, offset: at }).unwrap();
        }
    }

    #[test]
    fn pages_after_a_chapter_follow_the_chapter_sizes() {
        // A cover, two chapters, a short one, an empty one, the last.
        let weights = prefix_sums([10, 1000, 3000, 20, 0, 500].into_iter());
        let after = |chapter, pages| pages_after(&weights, chapter, pages);
        // 10 pages for 1000 bytes, and 3520 bytes to come.
        assert_eq!(after(1, 10), Some(35));
        assert_eq!(after(2, 30), Some(5));
        // Too short to tell, or empty.
        assert_eq!((after(0, 1), after(3, 2), after(4, 5)), (None, None, None));
        // Nothing comes after the last one, however short.
        assert_eq!((after(5, 1), after(5, 20)), (Some(0), Some(0)));
        // Off the end, and no chapters.
        assert_eq!((after(6, 10), after(usize::MAX, 10), pages_after(&[], 0, 10)), (None, None, None));
        // Sizes that would overflow.
        assert_eq!(pages_after(&[0, 1, u64::MAX], 0, 1000), None);
    }

    #[test]
    fn progress_is_saved_and_restored() {
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let mut r = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        for _ in 0..5 {
            r.turn(&mut s, true).unwrap();
        }
        let at = r.position();
        r.save(&mut s, false, None).unwrap();
        assert!(progress::load(&mut s, "/b.txt").is_none(), "five turns aren't saved yet");
        r.save(&mut s, true, None).unwrap();
        let r2 = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        assert_eq!(r2.position(), at);
        assert_eq!(progress::load_state(&mut s).recent, ["/b.txt"]);
    }

    #[test]
    fn progress_and_go_to_progress_agree() {
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let mut r = Reader::open(&mut s, "/b.txt", Settings::default(), engine()).unwrap();
        r.go_to_progress(&mut s, 0.5).unwrap();
        assert!((r.progress() - 0.5).abs() < 0.15, "{}", r.progress());
        assert_eq!(r.chapter_title(), Some("Chapter 2"));
        r.go_to_progress(&mut s, 1.0).unwrap();
        assert!(!r.turn(&mut s, true).unwrap(), "1.0 is the last page");
    }

    #[test]
    fn epub_skips_an_empty_cover_and_resolves_anchors() {
        let mut s = MemStorage::with(&[("/c.epub", include_bytes!("testdata/cover.epub"))]);
        let mut r = Reader::open(&mut s, "/c.epub", Settings::default(), engine()).unwrap();
        assert_eq!(r.book().title, "Tiếng Việt & Friends");
        assert_eq!(r.position().chapter, 1, "opens past the image-only cover");
        assert!(!r.turn(&mut s, false).unwrap(), "nothing to show before it");
        assert_eq!(r.position().chapter, 1);
        // "One, part B" points at an id inside chapter 1.
        assert!(r.toc_offset(1) > 0);
        r.go_to_toc(&mut s, 2).unwrap();
        assert_eq!((r.position().chapter, r.chapter_title()), (2, Some("Two")));
        r.go_to_toc(&mut s, 1).unwrap();
        assert_eq!(r.position().chapter, 1);
    }

    #[test]
    fn book_fonts_load_with_the_book_and_go_with_it() {
        let mut s = MemStorage::with(&[("/f.epub", include_bytes!("testdata/fonts.epub"))]);
        let e = engine();
        let on = Settings { book_fonts: true, ..Settings::default() };
        let mut r = Reader::open(&mut s, "/f.epub", on, e.clone()).unwrap();
        // Book Sans twice (IDPF and Adobe), in PSRAM: heap, not flash.
        assert_eq!(r.font_bytes(), 2 * include_bytes!("testdata/book-sans.ttf").len());
        let with = r.layout.clone();
        r.restyle(&mut s, Settings::default(), e.clone());
        assert_eq!((r.font_bytes(), e.book_bytes()), (0, 0), "off: the fonts are dropped");
        assert_ne!(r.layout, with, "and the chapter laid out again in the reader's font");
        r.restyle(&mut s, on, e.clone());
        assert_eq!(r.layout, with);
        // A new engine (another family picked) gets the book's fonts again.
        let other = engine();
        r.restyle(&mut s, on, other.clone());
        assert_eq!((e.book_bytes(), other.book_bytes() > 0), (0, true));
        // Another book's reader takes the engine's book fonts; this one
        // loads its own again when it's laid out next.
        let mut s2 = MemStorage::with(&[("/g.epub", include_bytes!("testdata/fonts.epub"))]);
        let second = Reader::open(&mut s2, "/g.epub", on, other.clone()).unwrap();
        assert_eq!(r.font_bytes(), 0);
        drop(second);
        r.restyle(&mut s, on, other.clone());
        assert!(r.font_bytes() > 0);
        drop(r);
        assert_eq!(other.book_bytes(), 0, "closing the book frees its fonts");
        // A TXT has none.
        let text = book_text();
        let mut s = MemStorage::with(&[("/b.txt", text.as_bytes())]);
        let r = Reader::open(&mut s, "/b.txt", on, e).unwrap();
        assert_eq!(r.font_bytes(), 0);
    }

    /// `epub` with its file `name` said to unpack to `size` bytes, in the
    /// zip's directory: what `open_if_quick` goes by.
    fn said_to_hold(epub: &[u8], name: &str, size: u64) -> Vec<u8> {
        let mut epub = epub.to_vec();
        // In a directory entry the name is 46 bytes in, the size 24.
        let at = epub.windows(name.len()).rposition(|w| w == name.as_bytes()).unwrap() - 46 + 24;
        epub[at..at + 4].copy_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
        epub
    }

    /// Whether `file`, saved at `place` if any, opens without the popup.
    fn quick(path: &str, file: &[u8], place: Option<u32>, book_fonts: bool) -> bool {
        let mut s = MemStorage::with(&[(path, file)]);
        if let Some(chapter) = place {
            progress::save(&mut s, path, Position { chapter, offset: 0 }, 0.5, false, None).unwrap();
        }
        Book::open_if_quick(&mut s, path, book_fonts).unwrap().is_some()
    }

    #[test]
    fn a_book_with_big_fonts_is_quick_only_without_them() {
        let epub = include_bytes!("testdata/fonts.epub");
        let with = |size| said_to_hold(epub, "OEBPS/fonts/sans.ttf", size);
        assert!(quick("/f.epub", epub, None, true));
        assert!(!quick("/f.epub", &with(BIG_FONTS_BYTES), None, true));
        assert!(quick("/f.epub", &with(BIG_FONTS_BYTES), None, false));
        // Too big to load, so it's never read.
        assert!(quick("/f.epub", &with(epub::MAX_FONT_FILE + 1), None, true));
    }

    #[test]
    fn a_book_is_quick_by_the_size_of_the_chapter_it_opens_in() {
        let big = include_bytes!("testdata/big.epub");
        let with = |size| said_to_hold(big, "c2.xhtml", size);
        // The largest ordinary chapter seen, and one a bit over the limit.
        assert!(quick("/b.epub", &with(108 << 10), Some(1), false));
        assert!(!quick("/b.epub", &with(200 << 10), Some(1), false));
        assert!(quick("/b.epub", &with(200 << 10), Some(0), false));
        // A place past the end (the file was replaced) opens the last one.
        let last = said_to_hold(&with(1 << 10), "c3.xhtml", 200 << 10);
        assert!(!quick("/b.epub", &last, Some(9), false));
        assert!(quick("/b.epub", &last, Some(0), false));
    }

    #[test]
    fn a_text_is_quick_by_its_size_whatever_its_chapters() {
        let paragraph = "The rain fell in torrents all night. ".repeat(10);
        let text = |bytes: usize| format!("Chapter 1\n\n{}", format!("{paragraph}\n\n").repeat(bytes / paragraph.len()));
        // One long chapter is split just past `txt::MAX_CHAPTER`.
        let long = text(390 << 10);
        let mut s = MemStorage::with(&[("/t.txt", long.as_bytes())]);
        let book = Book::open(&mut s, "/t.txt").unwrap();
        let largest = (0..book.chapter_count()).map(|c| book.chapter_bytes(c)).max().unwrap();
        assert!(largest > txt::MAX_CHAPTER as u64 && largest < BIG_CHAPTER_BYTES, "{largest}");
        assert!(quick("/t.txt", long.as_bytes(), None, false));
        assert!(!quick("/t.txt", text(600 << 10).as_bytes(), None, false));
    }

    #[test]
    fn missing_and_unknown_files_fail_cleanly() {
        let mut s = MemStorage::default();
        assert_eq!(Reader::open(&mut s, "/none.txt", Settings::default(), engine()).err(), Some(OpenError::Storage(StorageError::NotFound)));
    }

    #[test]
    fn a_changed_file_isnt_the_same_book() {
        let epub = include_bytes!("testdata/fonts.epub").to_vec();
        for (path, data) in [("/a.txt", b"Some text.".to_vec()), ("/a.epub", epub)] {
            let mut card = MemStorage::with(&[(path, &data)]);
            let book = Book::open(&mut card, path).unwrap();
            assert_eq!(book.is_unchanged(&mut card), Ok(true));
            // One byte of the EPUB's first entry's checksum, or of the text.
            let mut other = data.clone();
            let at = other.windows(4).position(|w| w == b"PK\x01\x02").map_or(3, |i| i + 16);
            other[at] ^= 1;
            card.files.insert(path.into(), other);
            assert_eq!(book.is_unchanged(&mut card), Ok(false), "{path}");
            for cut in [0, 1, data.len() / 2, data.len() - 1] {
                card.files.insert(path.into(), data[..cut].to_vec());
                assert_eq!(book.is_unchanged(&mut card), Ok(false), "{path} cut to {cut}");
            }
            card.files.clear();
            assert_eq!(book.is_unchanged(&mut card), Err(StorageError::NotFound));
            assert_eq!(book.is_unchanged(&mut MemStorage::no_card()), Err(StorageError::NoCard));
        }
    }
}
