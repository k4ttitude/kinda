//! Reading Stats in the UI: which events the tracker gets and when, and
//! what the stats screens show.
//!
//! The tracker may write the card when it takes an event. A page turn is
//! only noted, and recorded in `persist`, after the panel shows the page, so
//! the write never holds a turn back.

use alloc::{string::String, vec::Vec};

use super::{Refresh, Screen, Ui, prerender::fnv1a};
use crate::{
    reader::progress,
    screens::{STATS_ROWS, StatsBook},
    stats::{Event, Timestamp, Tracker},
    storage::{Storage, StorageError, stem},
};

/// Turns waiting for `persist`, which runs after every update: more than a
/// few means it isn't called, and then they are recorded at once.
const MAX_TURNS: usize = 16;

/// Where the tracker keeps the history. A test below fails if it moves.
const HISTORY: &str = "/.kinda/stats/history.json";

/// A mark of the history file on the card, `None` if there's none: another
/// mark later means that someone else changed it.
pub(super) fn history_mark(storage: &mut impl Storage) -> Result<Option<u64>, StorageError> {
    match storage.read(HISTORY) {
        Ok(data) => Ok(Some(fnv1a(&data))),
        Err(StorageError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The storage as the tracker gets it: notes the mark of each history it
/// writes, so nothing has to be read back.
pub(super) struct Noted<'a, S> {
    pub storage: &'a mut S,
    pub seen: &'a mut Option<u64>,
}

impl<S: Storage> Storage for Noted<'_, S> {
    fn books(&mut self) -> Result<Vec<String>, StorageError> {
        self.storage.books()
    }

    fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
        self.storage.fonts()
    }

    fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
        self.storage.files(dir, keep, max)
    }

    fn folders(&mut self, dir: &str, max: usize) -> Result<Vec<String>, StorageError> {
        self.storage.folders(dir, max)
    }

    fn remove(&mut self, path: &str) -> Result<(), StorageError> {
        self.storage.remove(path)
    }

    fn size(&mut self, path: &str) -> Result<u64, StorageError> {
        self.storage.size(path)
    }

    fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
        self.storage.read_at(path, offset, buf)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
        self.storage.write(path, data)?;
        if path == HISTORY {
            *self.seen = Some(fnv1a(data));
        }
        Ok(())
    }
}

impl<S: Storage> Ui<S> {
    /// Loads Reading Stats, unless that failed since the last
    /// `retry_stats`: this runs on inputs, and a history that can't load
    /// may take long to say so. Until it loads, events are dropped rather
    /// than saved over the history on the card.
    pub(super) fn load_stats(&mut self) {
        if self.stats.is_none() && self.stats_error.is_none() {
            match Tracker::load(&mut self.storage) {
                Ok(stats) => {
                    self.stats = Some(stats);
                    // Unreadable now though it was just read: `None`, so a
                    // later look says that it changed, and it's read again.
                    self.history_seen = history_mark(&mut self.storage).unwrap_or(None);
                }
                Err(e) => self.stats_error = Some(e),
            }
        }
    }

    /// `load_stats`, also after a failure: when a book or the stats open,
    /// or a book is marked finished.
    pub(super) fn retry_stats(&mut self) {
        self.stats_error = None;
        self.load_stats();
    }

    /// Opens or closes the stats session as the reader appears or goes.
    pub(super) fn sync_session(&mut self) {
        // Reading while the reader page is anywhere on the stack: a detour to
        // the status bar settings from the menu isn't a new session.
        let reading = self.stack.contains(&Screen::Reader);
        if reading == self.session {
            return;
        }
        if !reading {
            return self.close_session();
        }
        self.load_stats();
        let now = self.now();
        let Ui { stats: Some(stats), reader: Some(reader), storage, history_seen, .. } = self else { return };
        let book = reader.book().path.as_str();
        stats.record(Event::Opened { book, at: now }, &mut Noted { storage, seen: history_seen });
        self.pace = stats.pace(book);
        self.session = true;
    }

    /// Ends the open book's session, if one is open.
    pub(super) fn close_session(&mut self) {
        // Without a session this only drops them: they're no other book's.
        self.record_turns();
        if !self.session {
            return;
        }
        self.note_pages_left();
        let now = self.now();
        if let Ui { stats: Some(stats), reader: Some(reader), storage, history_seen, .. } = self {
            let book = reader.book().path.as_str();
            stats.record(Event::Closed { book, at: now }, &mut Noted { storage, seen: history_seen });
        }
        self.note_finished();
        self.session = false;
    }

    /// Tells the tracker that the open book is marked finished: it may have
    /// been before Kinda kept stats, or while they couldn't load.
    pub(super) fn note_finished(&mut self) {
        if let Ui { stats: Some(stats), reader: Some(reader), storage, history_seen, .. } = self
            && reader.finished()
        {
            stats.set_finished(reader.book().path.as_str(), true, &mut Noted { storage, seen: history_seen });
        }
    }

    /// A page of the open book was turned at `at`.
    pub(super) fn note_turn(&mut self, at: Option<Timestamp>, forward: bool) {
        if self.turns.len() >= MAX_TURNS {
            self.record_turns();
        }
        self.turns.push((at, forward));
    }

    /// Tells the tracker of the turns noted since the last call. They are
    /// all of the open book: closing its session records them first.
    pub(super) fn record_turns(&mut self) {
        if let Ui { stats: Some(stats), reader: Some(reader), storage, history_seen, session: true, turns, .. } = self {
            let mut storage = Noted { storage, seen: history_seen };
            for &(at, forward) in turns.iter() {
                stats.record(Event::PageTurned { book: reader.book().path.as_str(), at, forward }, &mut storage);
            }
        }
        self.turns.clear();
    }

    /// Tells the tracker how much of the open book is left, before its
    /// session ends.
    pub(super) fn note_pages_left(&mut self) {
        if let Ui { stats: Some(stats), reader: Some(reader), session: true, .. } = self {
            stats.set_pages_left(reader.pages_left().1);
        }
    }

    /// The summary, and a page for every `STATS_ROWS` books read.
    pub(super) fn stats_pages(&self) -> u16 {
        let books = self.stats.as_ref().map_or(0, Tracker::book_count);
        // Fits: the tracker keeps a few hundred books.
        u16::try_from(1 + books.div_ceil(STATS_ROWS)).unwrap_or(u16::MAX)
    }

    /// Reads what stats page `page` shows of its books: none on the summary.
    pub(super) fn fill_stats_page(&mut self, page: u16) {
        self.stats_books.clear();
        let (Some(stats), Some(before)) = (&self.stats, page.checked_sub(1)) else { return };
        let (library, shelf) = (self.library.as_ref().and_then(|l| l.as_ref().ok()), &self.shelf);
        let books: Vec<_> = stats.books().into_iter().skip(usize::from(before) * STATS_ROWS).take(STATS_ROWS).cloned().collect();
        for book in books {
            // The library knows every title once it was opened, home its own.
            let listed = library.and_then(|l| l.book(l.find(&book.path)?)).map(|b| b.title.as_str());
            let on_home = || shelf.current.iter().chain(&shelf.row).find(|r| r.path == book.path).map(|r| r.title.as_str());
            let title = listed.or_else(on_home).unwrap_or_else(|| stem(&book.path));
            // How far it's read; nothing when it was marked unread since.
            let saved = progress::load(&mut self.storage, &book.path);
            let finished = book.finished || saved.as_ref().is_some_and(|s| s.finished);
            self.stats_books.push(StatsBook { title: String::from(title), finished, progress: saved.map(|s| s.progress), book });
        }
    }

    pub(super) fn set_goal(&mut self, minutes: u16) {
        if let Some(stats) = &mut self.stats {
            stats.set_goal(minutes, &mut Noted { storage: &mut self.storage, seen: &mut self.history_seen });
        }
        self.act(super::Action::Back);
        self.mark(Refresh::Screen);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{format, vec::Vec};

    use super::{super::tests::*, *};
    use crate::{
        Key,
        input::Event as Input,
        nav::Action,
        stats::{BookTotals, Day},
        storage::MemStorage,
    };

    type Ui = super::super::Ui<MemStorage>;

    const SESSION: &str = "/.kinda/stats/session.json";
    /// 2026-12-22, a Tuesday, at 09:00.
    const NINE: Timestamp = Timestamp(9852 * Timestamp::DAY + 9 * Timestamp::HOUR);

    fn at(ui: &mut Ui, minute: u64) {
        ui.set_time(Some(NINE.plus_minutes(minute)));
    }

    /// `/b.txt` open since 09:00, its session begun.
    fn reading_at_nine() -> Ui {
        let mut ui = reading();
        at(&mut ui, 0);
        ui.sync_session();
        rendered(&mut ui);
        ui
    }

    /// Turns a page every minute, from minute `from` to `to`.
    fn turn_pages(ui: &mut Ui, from: u64, to: u64) {
        for minute in from..=to {
            at(ui, minute);
            ui.handle(Input::Key(Key::Next));
            rendered(ui);
            ui.persist();
        }
    }

    fn tracker(ui: &Ui) -> &Tracker {
        ui.stats.as_ref().expect("the card is readable")
    }

    #[test]
    fn the_mark_follows_the_history_the_tracker_writes() {
        let mut ui = reading_at_nine();
        turn_pages(&mut ui, 1, 3);
        ui.handle(Input::Key(Key::Home));
        assert!(ui.storage.files.contains_key(HISTORY), "still where the tracker writes");
        assert_eq!(history_mark(&mut ui.storage), Ok(ui.history_seen));
        assert!(ui.history_seen.is_some());
    }

    #[test]
    fn a_turn_writes_no_stats_before_the_panel_shows_it() {
        let mut ui = reading_at_nine();
        at(&mut ui, 10);
        ui.handle(Input::Key(Key::Next));
        rendered(&mut ui);
        assert!(!ui.storage.files.contains_key(SESSION), "the turn waits for `persist`");
        ui.persist();
        assert!(ui.storage.files.contains_key(SESSION));
        assert_eq!(tracker(&ui).today(NINE), Day { minutes: 10, pages: 1 });
    }

    #[test]
    fn turns_never_shown_still_count() {
        // Leaving before `persist` runs, and more turns than are kept.
        let mut ui = reading_at_nine();
        for _ in 0..MAX_TURNS + 3 {
            ui.handle(Input::Key(Key::Next));
        }
        at(&mut ui, 5);
        ui.handle(Input::Key(Key::Home));
        let pages = u32::try_from(MAX_TURNS + 3).expect("small");
        assert_eq!(tracker(&ui).book("/b.txt"), Some(BookTotals { minutes: 5, sessions: 1, pages }));
        assert!(ui.turns.is_empty());
    }

    #[test]
    fn a_detour_from_the_reader_is_one_session() {
        let mut ui = reading_at_nine();
        turn_pages(&mut ui, 1, 5);
        tap(&mut ui, 342, 600);
        ui.act(Action::Open(Screen::RuledLines));
        ui.sync_session();
        ui.act(Action::Back);
        ui.act(Action::Menu(false));
        turn_pages(&mut ui, 6, 8);
        ui.handle(Input::Key(Key::Home));
        assert_eq!(tracker(&ui).book("/b.txt"), Some(BookTotals { minutes: 8, sessions: 1, pages: 8 }));
    }

    #[test]
    fn sleep_saves_the_session() {
        let mut ui = reading_at_nine();
        turn_pages(&mut ui, 1, 3);
        ui.sleep();
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(tracker(&Ui::new(storage)).today(NINE), Day { minutes: 3, pages: 3 });
    }

    #[test]
    fn time_left_shows_from_the_second_session_and_holds_while_reading() {
        let mut ui = reading_at_nine();
        turn_pages(&mut ui, 1, 12);
        assert_eq!(ui.pace, None, "nothing to go by in the first session");
        ui.handle(Input::Key(Key::Home));
        ui.act(Action::OpenRecent(0));
        rendered(&mut ui);
        ui.sync_session();
        assert_eq!(ui.screen(), Screen::Reader);
        let pace = ui.pace.expect("12 pages in 12 minutes");
        turn_pages(&mut ui, 13, 40);
        assert_eq!(ui.pace, Some(pace));
        let reader = ui.reader().expect("open");
        let state = crate::screens::reader_state(reader, None, None, ui.pace);
        let (chapter, book) = reader.pages_left();
        assert_eq!(state.minutes_left_in_chapter, Some(chapter), "a page a minute");
        assert_eq!(state.minutes_left_in_book, book);
    }

    #[test]
    fn the_books_page_lists_what_was_read() {
        let mut ui = reading_at_nine();
        turn_pages(&mut ui, 1, 12);
        ui.handle(Input::Key(Key::Home));
        // The heatmap opens the stats.
        ui.act(Action::Open(Screen::Stats { page: 0 }));
        assert!(ui.stats_books.is_empty());
        rendered(&mut ui);
        ui.handle(Input::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Stats { page: 1 });
        let [shown] = ui.stats_books.as_slice() else { panic!("one book") };
        assert_eq!((shown.title.as_str(), shown.book.minutes, shown.book.pages), ("b", 12, 12));
        assert!(shown.progress.is_some() && shown.book.minutes_left().is_some());
        // The last page stays.
        ui.handle(Input::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Stats { page: 1 });
        rendered(&mut ui);
    }

    #[test]
    fn many_books_fill_more_pages_and_every_page_draws() {
        let books: Vec<_> = (1..=13).map(|i| format!(r#"{{"path":"/{i}.txt","minutes":{i},"sessions":1,"pages":40,"timed_pages":40,"last_session":{i}}}"#)).collect();
        let history = format!(r#"{{"last_session":13,"minutes":4294967295,"goal_min":30,"days":[[9852,4294967295,3]],"books":[{}]}}"#, books.join(","));
        let mut ui = Ui::new(MemStorage::with(&[("/.kinda/stats/history.json", history.as_bytes())]));
        assert_eq!(ui.stats_pages(), 4);
        for now in [None, Some(NINE), Some(Timestamp(0))] {
            ui.set_time(now);
            for (page, books) in [(0, 0), (1, 6), (2, 6), (3, 1)] {
                ui.act(Action::Open(Screen::Stats { page }));
                assert_eq!(ui.stats_books.len(), books);
                assert!(rendered(&mut ui).is_some());
            }
        }
    }

    #[test]
    fn the_goal_is_picked_and_saved() {
        let mut ui = Ui::new(MemStorage::default());
        at(&mut ui, 0);
        ui.act(Action::Open(Screen::Stats { page: 0 }));
        rendered(&mut ui);
        // The goal's row is under today's two numbers.
        tap(&mut ui, 300, 320);
        assert_eq!(ui.screen(), Screen::StatsGoal);
        rendered(&mut ui);
        // The fifth choice, 30 min.
        tap(&mut ui, 300, 2 + 48 + 96 + 4 * 96 + 48);
        assert_eq!(ui.screen(), Screen::Stats { page: 0 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(tracker(&Ui::new(storage)).goal_min(), 30);
    }

    #[test]
    fn without_a_card_nothing_is_recorded_or_overwritten() {
        let mut ui = super::super::Ui::new(crate::storage::NoCard);
        assert!(ui.stats.is_none());
        ui.act(Action::Open(Screen::Stats { page: 0 }));
        let Ok(refresh) = ui.render(&mut crate::view::NullTarget);
        assert!(refresh.is_some());
        ui.act(Action::Open(Screen::StatsGoal));
        ui.act(Action::SetGoal(30));
        assert_eq!(ui.screen(), Screen::Stats { page: 0 });
    }

    #[test]
    fn a_clock_that_starts_or_stops_draws_the_stats_again() {
        let mut ui = Ui::new(MemStorage::default());
        for screen in [Screen::Stats { page: 0 }, Screen::Home] {
            ui.set_time(None);
            ui.act(Action::Open(screen));
            rendered(&mut ui);
            for now in [Some(NINE), None] {
                ui.set_time(now);
                assert_eq!(rendered(&mut ui), Some(Refresh::Screen), "{screen:?} {now:?}");
            }
        }
        // A reading that only moves the clock on draws nothing.
        at(&mut ui, 0);
        rendered(&mut ui);
        at(&mut ui, 1);
        assert_eq!(rendered(&mut ui), None);
    }

    /// A card with a book and a damaged history it can't set aside, which
    /// counts how often that history is read.
    struct Stuck {
        card: MemStorage,
        history_reads: usize,
        broken: bool,
    }

    impl Storage for Stuck {
        fn books(&mut self) -> Result<Vec<String>, crate::storage::StorageError> {
            self.card.books()
        }
        fn fonts(&mut self) -> Result<Vec<String>, crate::storage::StorageError> {
            self.card.fonts()
        }
        fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, crate::storage::StorageError> {
            self.card.files(dir, keep, max)
        }
        fn remove(&mut self, path: &str) -> Result<(), crate::storage::StorageError> {
            self.card.remove(path)
        }
        fn size(&mut self, path: &str) -> Result<u64, crate::storage::StorageError> {
            self.history_reads += usize::from(path.ends_with("history.json"));
            self.card.size(path)
        }
        fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, crate::storage::StorageError> {
            self.card.read_at(path, offset, buf)
        }
        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), crate::storage::StorageError> {
            if self.broken { Err(crate::storage::StorageError::Io) } else { self.card.write(path, data) }
        }
    }

    #[test]
    fn a_history_that_cant_load_is_not_read_on_every_turn() {
        let text = "Words of the chapter go on for a while here. ".repeat(400);
        let card = MemStorage::with(&[("/b.txt", text.as_bytes()), ("/.kinda/stats/history.json", b"{")]);
        let mut ui = super::super::Ui::new(Stuck { card, history_reads: 0, broken: true });
        ui.set_time(Some(NINE));
        ui.open_book("/b.txt");
        ui.sync_session();
        let before = ui.storage.history_reads;
        for _ in 0..3 {
            ui.handle(Input::Key(Key::Next));
            let Ok(_) = ui.render(&mut crate::view::NullTarget);
            ui.persist();
        }
        assert!(ui.stats.is_none());
        assert_eq!(ui.storage.history_reads, before);
        // Opening the stats tries again: the card takes writes now.
        ui.storage.broken = false;
        ui.act(Action::Open(Screen::Stats { page: 0 }));
        assert!(ui.stats.is_some());
        assert!(ui.storage.card.files.contains_key("/.kinda/stats/history.bad.json"));
    }

    #[test]
    fn a_book_finished_before_stats_counts_once_its_read() {
        let mut ui = reading_at_nine();
        if let Some(reader) = &mut ui.reader {
            reader.set_finished(true);
        }
        turn_pages(&mut ui, 1, 3);
        ui.handle(Input::Key(Key::Home));
        assert_eq!(tracker(&ui).finished(), 1);
        // And when reading ends with the power key.
        let mut ui = reading_at_nine();
        if let Some(reader) = &mut ui.reader {
            reader.set_finished(true);
        }
        ui.sleep();
        assert_eq!(tracker(&ui).finished(), 1);
    }

    #[test]
    fn opening_the_same_book_again_tries_the_stats_again() {
        let card = MemStorage::with(&[("/b.txt", b"A few words."), ("/.kinda/stats/history.json", b"{")]);
        let mut ui = super::super::Ui::new(Stuck { card, history_reads: 0, broken: true });
        ui.open_book("/b.txt");
        ui.handle(Input::Key(Key::Home));
        assert!(ui.stats.is_none());
        ui.storage.broken = false;
        ui.open_book("/b.txt");
        assert!(ui.stats.is_some());
    }

    #[test]
    fn a_book_read_to_its_end_has_nothing_left() {
        let mut ui = reading_at_nine();
        turn_pages(&mut ui, 1, 12);
        // To the last page, from wherever that is.
        while ui.reader().is_some_and(|r| r.progress() < 1.0) {
            ui.handle(Input::Key(Key::Next));
            ui.persist();
        }
        ui.handle(Input::Key(Key::Home));
        assert_eq!(tracker(&ui).books()[0].minutes_left(), Some(0));
    }
}
