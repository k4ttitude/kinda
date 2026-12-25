//! The library on `Ui`: indexing between inputs, the page on screen,
//! changing its sort, folder and view, and book details (mark, delete).

use alloc::{rc::Rc, string::String, vec::Vec};

use embedded_graphics::prelude::Size;

use super::{Refresh, Screen, Ui, stats::Noted};
use crate::{
    cover::{self, Fit},
    library::{Library, View},
    reader::progress,
    screens::{self, Details, LibraryPage, Shown, Status},
    stats::Timestamp,
    storage::{Storage, StorageError},
    strings as s,
};

/// How often the indexing popup redraws its progress: each redraw is a
/// panel update, about half a second the device can't index.
const INDEX_REDRAW_MS: u64 = 3000;

/// How far a saved book is, for the library.
fn status_of(saved: Option<&progress::Saved>) -> Status {
    match saved {
        None => Status::New,
        Some(s) if s.finished => Status::Done,
        // Fits: 0.0 to 100.0.
        Some(s) => Status::Reading((s.progress.clamp(0.0, 1.0) * 100.0) as u8),
    }
}

impl<S: Storage> Ui<S> {
    /// Whether the library on screen has background work: books to index,
    /// or covers on its page not looked for yet.
    pub(super) fn library_work(&self) -> bool {
        let Some(Ok(library)) = &self.library else { return false };
        // A job behind the "Loading" popup goes first.
        self.waiting.is_none() && matches!(self.screen(), Screen::Library { .. } | Screen::LibraryPick(_)) && library.indexing().is_some()
    }

    /// One step of indexing. The first only puts the "Indexing" popup up,
    /// over the library already drawn with empty covers; the next ones read
    /// a book each, redrawing the popup's progress every
    /// `INDEX_REDRAW_MS`. Once done the popup goes and the covers show.
    pub(super) fn library_step(&mut self) {
        if !self.library_page.popup {
            self.library_page.popup = true;
            self.index_drawn_ms = self.clock_ms;
            self.mark(Refresh::Partial);
            return;
        }
        let Ui { library: Some(Ok(library)), storage, .. } = self else { return };
        if library.index_step(storage) {
            self.library_page.popup = false;
            let page = self.library_page.page;
            self.fill_library_page(page);
            self.mark(Refresh::Screen);
        } else if self.clock_ms.saturating_sub(self.index_drawn_ms) >= INDEX_REDRAW_MS {
            self.index_drawn_ms = self.clock_ms;
            self.mark(Refresh::Partial);
        }
    }

    /// How many pages the library has, at least one.
    pub(super) fn library_pages(&self) -> u16 {
        let pages = self.library.as_ref().and_then(|l| l.as_ref().ok()).map_or(1, Library::pages);
        u16::try_from(pages).unwrap_or(u16::MAX)
    }

    /// The library page's books with their statuses and covers, from the
    /// cache only (indexing makes them): a page turn never decodes. While
    /// indexing, no covers: the page shows empty outlines under the popup.
    pub(super) fn fill_library_page(&mut self, page: u16) {
        let Ui { library: Some(Ok(library)), storage, library_page, .. } = self else {
            self.library_page = LibraryPage::default();
            return;
        };
        let page = page.min(u16::try_from(library.pages() - 1).unwrap_or(u16::MAX));
        let wh = match library.view() {
            View::List => screens::COVER_S,
            View::Grid => screens::COVER_GRID,
        };
        let size = Size::new(u32::from(wh.0), u32::from(wh.1));
        let indexing = library.indexing().is_some();
        let mut missing = Vec::new();
        let old = core::mem::take(&mut library_page.books);
        library_page.page = page;
        library_page.books = library
            .page(usize::from(page))
            .iter()
            .filter_map(|&i| {
                let book = library.book(i)?;
                // Fits: at most `library::MAX_BOOKS` books.
                let index = u16::try_from(i).ok()?;
                let status = status_of(progress::load(storage, &book.path).as_ref());
                let kept = old.iter().find(|s| s.book == index && s.cover.as_ref().is_some_and(|c| c.size() == size));
                let cover = match kept {
                    Some(s) => s.cover.clone(),
                    None if indexing => None,
                    None => match cover::cached(storage, &book.path, wh.0, wh.1, Fit::Crop) {
                        Ok(image) => {
                            if image.is_none() {
                                missing.push(i);
                            }
                            image.map(Rc::new)
                        }
                        Err(_) => None,
                    },
                };
                Some(Shown { book: index, status, cover })
            })
            .collect();
        // Covers gone from the cache are made again, with the popup.
        for i in missing {
            library.requeue(i);
        }
    }

    /// Changes how the library sorts, filters or shows, then goes back to
    /// it (from a picker) on its first page.
    pub(super) fn change_library(&mut self, change: impl FnOnce(&mut Library)) {
        let Some(Ok(library)) = &mut self.library else { return };
        change(library);
        if let Screen::LibraryPick(_) = self.screen() {
            self.stack.pop();
        }
        if let Some(top) = self.stack.last_mut()
            && let Screen::Library { .. } = top
        {
            *top = Screen::Library { page: 0 };
        }
        self.fill_library_page(0);
        self.mark(Refresh::Screen);
    }

    pub(super) fn library_path(&self, i: u16) -> Option<String> {
        let library = self.library.as_ref()?.as_ref().ok()?;
        library.book(usize::from(i)).map(|b| b.path.clone())
    }

    /// Book details for library book `i`, read from the card.
    pub(super) fn details_of(&mut self, i: u16) -> Option<Details> {
        let book = self.library.as_ref()?.as_ref().ok()?.book(usize::from(i))?.clone();
        let saved = progress::load(&mut self.storage, &book.path);
        let size = if book.size > 1 { book.size } else { self.storage.size(&book.path).unwrap_or(0) };
        let (w, h) = screens::COVER_L;
        let cover = cover::load(&mut self.storage, &book.path, w, h, Fit::Crop).ok().map(Rc::new);
        Some(Details {
            book: i,
            folder: String::from(book.folder()),
            epub: book.is_epub(),
            size,
            status: status_of(saved.as_ref()),
            read_at: saved.as_ref().and_then(|s| s.read_at).map(Timestamp),
            cover,
            title: book.title,
            author: book.author,
        })
    }

    /// Marks library book `i` finished, or unread (its progress forgotten).
    pub(super) fn mark_book(&mut self, i: u16, finished: bool) {
        let Some(path) = self.library_path(i) else { return };
        let result = if finished {
            // A failed read mustn't write the start over the real place.
            let saved = match progress::try_load(&mut self.storage, &path) {
                Ok(saved) => saved,
                Err(_) => return self.card_error(s::CANT_SAVE),
            };
            let saved = saved.unwrap_or(progress::Saved { path: path.clone(), chapter: 0, offset: 0, progress: 0.0, finished, read_at: None });
            if let Some(reader) = self.reader.as_mut().filter(|r| r.book().path == path) {
                reader.set_finished(true);
            }
            progress::write(&mut self.storage, &progress::Saved { finished: true, ..saved })
        } else {
            // The open book would save its place again: close it first.
            self.close_reader_of(&path);
            self.forget_book(&path)
        };
        if result.is_err() {
            return self.card_error(s::CANT_SAVE);
        }
        self.retry_stats();
        if let Some(stats) = &mut self.stats {
            stats.set_finished(&path, finished, &mut Noted { storage: &mut self.storage, seen: &mut self.history_seen });
        }
        self.details = self.details_of(i);
        self.mark(Refresh::Partial);
    }

    /// Deletes library book `i` with its progress, back to the library.
    pub(super) fn delete_book(&mut self, i: u16) {
        let Some(path) = self.library_path(i) else { return };
        // The file first: if that fails, the open book keeps its place.
        if self.storage.remove(&path).is_err() {
            return self.card_error(s::CANT_DELETE);
        }
        if let Some(Ok(library)) = &mut self.library {
            library.remove(&mut self.storage, usize::from(i));
        }
        self.close_reader_of(&path);
        // A failure here leaves a progress file without its book: harmless.
        self.forget_book(&path).unwrap_or(());
        self.details = None;
        // Books after it moved down one: none of the page's covers is kept.
        self.library_page.books.clear();
        while matches!(self.screen(), Screen::Book { .. } | Screen::DeleteBook { .. }) {
            self.stack.pop();
        }
        self.load_recent();
        let page = if let Screen::Library { page } = self.screen() { page.min(self.library_pages() - 1) } else { 0 };
        if let Some(top @ Screen::Library { .. }) = self.stack.last_mut() {
            *top = Screen::Library { page };
        }
        self.fill_library_page(page);
        self.mark(Refresh::Screen);
    }

    /// Removes `path`'s progress file and its place in the recent books.
    fn forget_book(&mut self, path: &str) -> Result<(), StorageError> {
        self.storage.remove(&progress::progress_path(path))?;
        progress::update_state(&mut self.storage, |state| state.recent.retain(|p| p != path))?;
        // The lock screen reads the current book. The row and its count are
        // made again on the way home (`arrived`).
        if self.shelf.current.as_ref().is_some_and(|r| r.path == path) {
            self.shelf.current = None;
        }
        Ok(())
    }

    /// Closes the open book if it's `path` (its reading session too), and
    /// takes the reader's screens off the stack.
    fn close_reader_of(&mut self, path: &str) {
        if self.reader.as_ref().is_none_or(|r| r.book().path != path) {
            return;
        }
        self.close_session();
        self.reader = None;
        self.stack.retain(|s| !matches!(s, Screen::Reader | Screen::Lookup { .. } | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. }));
    }

    /// Says the card failed, under `title`.
    fn card_error(&mut self, title: &'static str) {
        self.notice_title = title;
        self.notice = String::from(s::CARD_ERROR);
        self.open(Screen::Notice);
    }
}
