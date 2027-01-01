//! A card that is taken out or put in while Kinda runs. The firmware
//! notices (`check_card` in `fw/src/main.rs`) and mounts it again: what was
//! read from it before may be old by then.
//!
//! While the card is out, reading goes on as far as the open chapter goes,
//! and what couldn't be saved waits in memory. Every other screen goes to
//! Home, which says there's no card.

use alloc::{rc::Rc, string::String};

use super::{DeviceChanges, Drive, Overlay, Refresh, Screen, Ui, save_typography_to, stats::Noted};
use crate::{
    reader::{
        OpenError,
        engine::{FontEngine, Render},
        layout::Settings,
        progress,
    },
    ruled,
    screens::{LibraryPage, RowState, Shelf},
    statusbar::{self, Changes},
    stats::Event as StatsEvent,
    storage::{Storage, StorageError},
    strings as s,
};

/// Which card came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// The first since the start.
    First,
    /// The one that was out, perhaps changed meanwhile.
    Same,
    /// Another than the one that was out.
    Other,
}

impl<S: Storage> Ui<S> {
    /// Whether a book is being read: its page, or a screen over it.
    fn reading(&self) -> bool {
        self.reader.is_some() && self.stack.contains(&Screen::Reader)
    }

    /// The card is out: the storage gives `NoCard` from now on.
    pub fn card_gone(&mut self) {
        self.card_out = true;
        // Lists of what isn't there. Home and the library list it again.
        self.library = Some(Err(StorageError::NoCard));
        self.library_page = LibraryPage::default();
        self.details = None;
        self.repeating = None;
        // A job behind the popup would only fail.
        let mut uncovered = self.waiting.take().is_some();
        if self.reading() {
            // An entry shown stays; reading word lists can't go on.
            if self.dictionary_work() {
                self.close_lookup();
            }
            if self.screen() == Screen::Notice {
                // It said that the card gave an error: now it's known why.
                self.stack.pop();
                uncovered = true;
            }
            if uncovered {
                self.mark(Refresh::Screen);
            }
            self.show_card_out();
        } else {
            self.shelf = Shelf { state: RowState::NoCard, ..Shelf::default() };
            self.stack.clear();
            self.stack.push(Screen::Home);
            self.mark(Refresh::Screen);
        }
    }

    /// Says so over the page, until the next input. Not over a dialog or
    /// the pull-down: the next page that needs the card says it again.
    fn show_card_out(&mut self) {
        if !matches!(self.overlay, Some(Overlay::LowBattery(_) | Overlay::Frontlight)) {
            self.show(Overlay::CardOut, None);
        }
    }

    /// A move in the open book failed, which left it where it was: says why.
    pub(super) fn book_error(&mut self, e: OpenError) {
        if e == OpenError::Storage(StorageError::NoCard) {
            return self.show_card_out();
        }
        self.notice = String::from(s::CARD_ERROR);
        self.notice_title = s::CANT_OPEN;
        self.open(Screen::Notice);
    }

    /// A card came, mounted as `storage`. Call it also when the card was
    /// back before `card_gone`. False if the card didn't answer long enough
    /// to be read: what this remembers may differ from what's on it, so it
    /// has to be refused, mounted again and passed here once more.
    #[must_use]
    pub fn card_came(&mut self, storage: S, came: Came) -> bool {
        let was_out = core::mem::take(&mut self.card_out);
        match came {
            Came::First => self.start_over(storage),
            Came::Other => {
                // Nothing that belongs to the old card goes to this one.
                self.device_unsaved = DeviceChanges::NONE;
                self.status_bar_unsaved = Changes::default();
                self.dictionary.forget_unsaved();
                self.net.forget_unsaved();
                self.start_over(storage);
            }
            Came::Same => {
                if let Err(storage) = self.same_card(storage, was_out) {
                    // All that waits still waits.
                    self.storage = storage;
                    self.card_out = true;
                    return false;
                }
            }
        }
        self.drop_old_part();
        true
    }

    /// The card is back, perhaps changed on a PC: saves what waited, then
    /// reads everything from it that a start reads. Gives the storage back
    /// if the card goes again meanwhile; nothing is lost then.
    fn same_card(&mut self, mut storage: S, was_out: bool) -> Result<(), S> {
        let Ok(book) = self.book_on(&mut storage) else { return Err(storage) };
        let Ok(same_history) = self.history_is_ours(&mut storage) else { return Err(storage) };
        if self.save_waiting(&mut storage, book, same_history).is_err() {
            return Err(storage);
        }
        let mut new = Self::boxed(storage);
        // The last read: had the card gone before it, it would fail too.
        let state = progress::try_load_state(&mut new.storage);
        if state == Err(StorageError::NoCard) {
            return Err(new.storage);
        }

        let old_look = (self.settings, self.render, self.ruled, self.status_bar.clone());
        self.storage = new.storage;
        self.library = new.library;
        self.shelf = new.shelf;
        self.library_page = LibraryPage::default();
        self.details = None;
        self.reread_net();
        if new.device_loaded {
            self.device = self.device_unsaved.merged(&self.device, new.device);
        }
        self.device_loaded = new.device_loaded;
        if new.status_bar_loaded {
            self.status_bar.merge(new.status_bar, self.status_bar_unsaved);
            self.status_bar_bad_file = new.status_bar_bad_file;
        }
        self.status_bar_loaded = new.status_bar_loaded;
        if state.is_ok() && !self.typography_unsaved {
            (self.settings, self.render, self.ruled) = (new.settings, new.render, new.ruled);
        }
        if !same_history {
            // A PC changed the history: it counts, and the session that was
            // only in memory doesn't.
            (self.stats, self.stats_error, self.history_seen) = (new.stats, new.stats_error, new.history_seen);
            self.session = false;
            self.turns.clear();
        }
        self.dictionary.card_changed(state.is_ok().then_some(new.dictionary));
        self.save_device();
        self.save_status_bar();
        self.save_dictionary();
        self.save_net();
        self.show_what_changed(book, was_out, &old_look);
        Ok(())
    }

    /// Brings the screen in line with a card that was read again.
    fn show_what_changed(&mut self, book: OnCard, was_out: bool, old: &(Settings, Render, ruled::Settings, statusbar::Config)) {
        let reading = self.reading();
        if matches!(book, OnCard::Changed | OnCard::Unreadable) {
            // The open pages can't go on, and if it changed, the place in
            // them means nothing any more.
            self.close_session();
            self.reader = None;
        }
        if core::mem::take(&mut self.fonts_doubtful) {
            // Fonts were asked for while the card was out: load them again.
            // The reader lets go of the old ones first: two sets of fonts
            // may not fit in the heap.
            if let Some(reader) = &mut self.reader {
                reader.set_engine(Rc::new(FontEngine::builtin()));
            }
            self.engine = None;
            self.restyle = self.reader.is_some();
        }
        self.restyle |= self.settings != old.0 && self.reader.is_some();
        if self.restyle || self.reader.is_some() {
            self.engine().set_render(self.render);
        }
        let new_look = self.restyle || (self.render, self.ruled) != (old.1, old.2) || self.status_bar != old.3;
        if self.overlay == Some(Overlay::CardOut) {
            self.close_overlay();
        }

        let top = self.screen();
        // They show a book by its place in the old list.
        let lists_book = |s: &Screen| matches!(s, Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::LibraryPick(_));
        let from_card = |s: &Screen| lists_book(s) || matches!(s, Screen::Library { .. } | Screen::Home | Screen::Notice | Screen::UsbDrive(Drive::NoCard));
        if reading && self.reader.is_some() {
            self.stack.retain(|s| !lists_book(s) && !matches!(s, Screen::Notice | Screen::Lookup { .. }));
        } else if was_out || reading || from_card(&top) || self.status_bar != old.3 {
            self.stack.clear();
            self.stack.push(Screen::Home);
            self.waiting = None;
            self.mark(Refresh::Screen);
        }
        if let Screen::Library { page } = self.screen() {
            // A job may name a book by its place in the old list.
            self.waiting = None;
            self.fill_library_page(page);
            self.mark(Refresh::Screen);
        }
        // Also under another screen: going back doesn't list them.
        if self.stack.iter().any(|s| matches!(s, Screen::Dictionary { .. } | Screen::ReaderDefaults)) {
            self.list_dictionaries();
            // The list may be shorter now.
            for screen in self.stack.iter_mut().filter(|s| matches!(s, Screen::Dictionary { .. })) {
                *screen = Screen::Dictionary { page: 0 };
            }
            self.mark(Refresh::Screen);
        }
        if new_look || self.screen() != top {
            self.mark(Refresh::Screen);
        }
        self.tidy_lookup();
        self.sync_session();
    }

    /// Whether the open book is still the one on the card. The error: the
    /// card is out again.
    fn book_on(&self, storage: &mut S) -> Result<OnCard, CardOut> {
        let Some(reader) = &self.reader else { return Ok(OnCard::NoBook) };
        let mut look = || reader.book().is_unchanged(storage);
        // A card just put in may give an error once.
        match look().or_else(|_| look()) {
            Ok(true) => Ok(OnCard::Same),
            Ok(false) | Err(StorageError::NotFound) => Ok(OnCard::Changed),
            Err(StorageError::NoCard) => Err(CardOut),
            // It's there, but can't be read: closed, with its place saved.
            Err(StorageError::Io | StorageError::TooBig) => Ok(OnCard::Unreadable),
        }
    }

    /// Whether the reading history on the card is the one the tracker last
    /// read or wrote. One that can't be read counts as another: keeping the
    /// file is worth more than the minutes that are only in memory.
    fn history_is_ours(&self, storage: &mut S) -> Result<bool, CardOut> {
        match super::stats::history_mark(storage).or_else(|_| super::stats::history_mark(storage)) {
            Ok(mark) => Ok(self.stats.is_some() && mark == self.history_seen),
            Err(StorageError::NoCard) => Err(CardOut),
            Err(StorageError::Io | StorageError::NotFound | StorageError::TooBig) => Ok(false),
        }
    }

    /// Saves to `storage` what couldn't be saved before. What fails for
    /// another reason than a missing card, a full one for example, goes on
    /// waiting.
    fn save_waiting(&mut self, storage: &mut S, book: OnCard, same_history: bool) -> Result<(), CardOut> {
        let now = self.now();
        let out = |r: Result<(), StorageError>| if r == Err(StorageError::NoCard) { Err(CardOut) } else { Ok(()) };
        if let (Some(reader), OnCard::Same | OnCard::Unreadable) = (&mut self.reader, book) {
            out(reader.save(storage, true, now))?;
        }
        out(save_typography_to(storage, &mut self.typography_unsaved, &mut self.font_unsaved, &self.settings, (self.render, self.ruled)))?;
        // While reading, the tracker saves by itself later.
        if same_history && !self.reading()
            && let Some(stats) = &mut self.stats
        {
            stats.record(StatsEvent::Sleeping { at: now }, &mut Noted { storage, seen: &mut self.history_seen });
        }
        Ok(())
    }
}

/// The card went again.
struct CardOut;

/// How the open book compares with the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnCard {
    NoBook,
    Same,
    /// Replaced, or deleted.
    Changed,
    Unreadable,
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec::Vec};

    use super::{super::tests::*, *};
    use crate::{
        Event, Key,
        device::Device,
        nav::{Action, Pick},
        power::Battery,
        reader::Position,
        stats::Timestamp,
        storage::MemStorage,
        view::NullTarget,
    };

    type Ui = super::super::Ui<MemStorage>;

    const BOOK: &str = "/b.txt";

    /// Takes the card out: `ui` has storage without one, as in the firmware.
    fn pull(ui: &mut Ui) -> MemStorage {
        let card = core::mem::replace(ui.storage_mut(), MemStorage::no_card());
        ui.card_gone();
        card
    }

    fn turn(ui: &mut Ui, times: usize) {
        for _ in 0..times {
            ui.handle(Event::Key(Key::Next));
            rendered(ui);
            ui.persist();
        }
    }

    fn place(ui: &Ui) -> Position {
        ui.reader().unwrap().position()
    }

    /// The place a start from `card` opens the book at.
    fn saved_place(card: &MemStorage) -> Option<Position> {
        let mut card = MemStorage { files: card.files.clone(), ..MemStorage::default() };
        progress::load(&mut card, BOOK).map(|s| Position { chapter: s.chapter, offset: s.offset })
    }

    #[test]
    fn home_and_settings_say_that_the_card_is_out_and_the_books_return() {
        for screen in [Screen::Home, Screen::Settings, Screen::Library { page: 0 }, Screen::Display] {
            let mut ui = reading();
            ui.handle(Event::Key(Key::Home));
            if screen != Screen::Home {
                ui.act(Action::Open(screen));
            }
            rendered(&mut ui);
            let card = pull(&mut ui);
            assert_eq!((ui.screen(), ui.shelf.state), (Screen::Home, RowState::NoCard), "{screen:?}");
            assert!(ui.shelf.current.is_none());
            assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
            assert!(ui.card_came(card, Came::Same));
            assert_eq!(ui.screen(), Screen::Home);
            assert_eq!(ui.shelf.current.as_ref().map(|r| r.path.as_str()), Some(BOOK));
        }
    }

    #[test]
    fn the_page_stays_with_a_message_and_reading_goes_on() {
        let mut ui = reading();
        turn(&mut ui, 1);
        let at = place(&ui);
        let card = pull(&mut ui);
        assert_eq!((ui.screen(), ui.overlay()), (Screen::Reader, Some(Overlay::CardOut)));
        let Ok(refresh) = ui.render(&mut NullTarget);
        assert_eq!(refresh, Some(Refresh::Partial), "only the message is drawn");
        assert_eq!(place(&ui), at);

        // A TXT book is in memory whole: it reads on.
        turn(&mut ui, 30);
        assert_ne!(place(&ui), at);
        assert_eq!((ui.screen(), ui.overlay()), (Screen::Reader, None), "the message went with the input");

        let at = place(&ui);
        assert_ne!(saved_place(&card), Some(at));
        assert!(ui.card_came(card, Came::Same));
        assert_eq!((ui.screen(), ui.overlay(), place(&ui)), (Screen::Reader, None, at));
        assert_eq!(saved_place(ui.storage_mut()), Some(at), "the place that waited is saved");
    }

    #[test]
    fn an_epub_chapter_that_needs_the_card_says_so() {
        let epub = include_bytes!("../reader/testdata/fonts.epub");
        let mut ui = Ui::new(MemStorage::with(&[("/f.epub", epub)]));
        ui.open_book("/f.epub");
        rendered(&mut ui);
        let card = pull(&mut ui);
        let last = ui.reader().unwrap().book().chapter_count() - 1;
        let at = place(&ui);
        ui.act(Action::Open(Screen::GoTo { mode: super::super::GoMode::Percent, value: 0 }));
        ui.act(Action::GoStep(100));
        ui.act(Action::GoConfirm);
        rendered(&mut ui);
        assert!(last > 0);
        assert_eq!((ui.screen(), ui.overlay(), place(&ui)), (Screen::Reader, Some(Overlay::CardOut), at));
        assert!(ui.card_came(card, Came::Same));
        ui.act(Action::Open(Screen::GoTo { mode: super::super::GoMode::Percent, value: 0 }));
        ui.act(Action::GoStep(100));
        ui.act(Action::GoConfirm);
        rendered(&mut ui);
        assert_eq!(place(&ui).chapter as usize, last, "with the card it goes there");
    }

    #[test]
    fn a_card_back_at_once_changes_nothing_on_screen() {
        let mut ui = reading();
        turn(&mut ui, 2);
        let at = place(&ui);
        let card = core::mem::take(ui.storage_mut());
        assert!(ui.card_came(card, Came::Same));
        let Ok(refresh) = ui.render(&mut NullTarget);
        assert_eq!((refresh, ui.screen(), place(&ui)), (None, Screen::Reader, at));

        // Nor on a settings screen; the books are listed again after it.
        ui.handle(Event::Key(Key::Home));
        ui.act(Action::Open(Screen::Settings));
        rendered(&mut ui);
        let mut card = core::mem::take(ui.storage_mut());
        card.files.insert("/new.txt".into(), b"hello".to_vec());
        assert!(ui.card_came(card, Came::Same));
        assert_eq!(ui.screen(), Screen::Settings);
        ui.act(Action::Back);
        assert!(ui.shelf.row.iter().any(|r| r.path == "/new.txt"));
    }

    #[test]
    fn a_book_changed_or_deleted_meanwhile_goes_home() {
        for change in [None, Some(&b"Another text altogether."[..])] {
            let mut ui = reading();
            turn(&mut ui, 1);
            let mut card = pull(&mut ui);
            turn(&mut ui, 1);
            match change {
                Some(text) => card.files.insert(BOOK.into(), text.to_vec()),
                None => card.files.remove(BOOK),
            };
            let before = saved_place(&card);
            assert!(ui.card_came(card, Came::Same));
            assert_eq!(ui.screen(), Screen::Home);
            assert!(ui.reader().is_none());
            assert_eq!(saved_place(ui.storage_mut()), before, "the old text's place isn't saved over it");
        }
    }

    #[test]
    fn a_replaced_book_of_the_same_size_is_noticed() {
        let mut ui = reading();
        let mut card = pull(&mut ui);
        card.files.get_mut(BOOK).unwrap().iter_mut().rev().take(5).for_each(|b| *b = b'x');
        assert!(ui.card_came(card, Came::Same));
        assert_eq!(ui.screen(), Screen::Home);
    }

    #[test]
    fn settings_changed_on_a_pc_meanwhile_count() {
        let mut ui = reading();
        ui.set_power(crate::device::Power { sleep_after_min: 5, ..ui.device.power });
        let mut card = pull(&mut ui);
        // The PC sets the sleep time, the user the light.
        let mut device = Device::load(&mut card).unwrap();
        device.power.sleep_after_min = 30;
        device.save(&mut card).unwrap();
        ui.handle(Event::PullDown);
        ui.handle(Event::Key(Key::VolumeUp));
        ui.handle(Event::PullUp);
        let brightness = ui.light().brightness;

        assert!(ui.card_came(card, Came::Same));
        assert_eq!(ui.screen(), Screen::Reader);
        let on_card = Device::load(ui.storage_mut()).unwrap();
        for device in [&ui.device, &on_card] {
            assert_eq!((device.power.sleep_after_min, device.light.brightness), (30, brightness));
        }
    }

    #[test]
    fn stats_read_without_the_card_are_saved_when_its_back() {
        let nine = Timestamp(9852 * Timestamp::DAY + 9 * Timestamp::HOUR);
        let mut ui = reading();
        ui.set_time(Some(nine));
        ui.sync_session();
        let mut card = pull(&mut ui);
        for minute in 1..=3 {
            ui.set_time(Some(nine.plus_minutes(minute)));
            turn(&mut ui, 1);
        }
        // To Home, still without it.
        ui.handle(Event::Key(Key::Home));
        assert_eq!((ui.screen(), ui.shelf.state), (Screen::Home, RowState::NoCard));
        card.fail_writes = false;
        assert!(ui.card_came(card, Came::Same));
        assert_eq!(ui.stats.as_ref().unwrap().book(BOOK).map(|b| b.minutes), Some(3));
        assert_ne!(saved_place(ui.storage_mut()), None, "and the place");
    }

    #[test]
    fn typography_set_without_the_card_is_kept() {
        let mut ui = reading();
        ui.handle(Event::Key(Key::Home));
        let card = pull(&mut ui);
        let size = ui.settings.size;
        assert!(ui.step(super::super::Stepped::Size, 4));
        ui.persist();
        assert!(ui.card_came(card, Came::Same));
        assert_eq!(ui.settings.size, size + 4);
        assert_eq!(Ui::new(core::mem::take(ui.storage_mut())).settings.size, size + 4);
    }

    #[test]
    fn nothing_of_the_old_card_goes_to_another_one() {
        let mut ui = reading();
        turn(&mut ui, 1);
        pull(&mut ui);
        turn(&mut ui, 2);
        ui.handle(Event::PullDown);
        ui.handle(Event::Key(Key::VolumeUp));
        ui.handle(Event::PullUp);
        ui.step(super::super::Stepped::Size, 4);
        ui.persist();
        // The other card even has a book at the same path.
        let other = MemStorage::with(&[(BOOK, b"Another book."), ("/.kinda/state.json", br#"{"recent":[]}"#)]);
        let files = other.files.clone();
        assert!(ui.card_came(other, Came::Other));
        assert_eq!(ui.screen(), Screen::Home);
        rendered(&mut ui);
        ui.persist();
        ui.sleep();
        let changed: Vec<_> = ui.storage_mut().files.iter().filter(|(path, data)| files.get(*path) != Some(*data)).map(|(path, _)| path.to_string()).collect();
        assert_eq!(changed, Vec::<String>::new());
    }

    #[test]
    fn a_low_battery_dialog_isnt_replaced_by_the_message() {
        let mut ui = reading();
        ui.set_battery(Some(Battery { percent: 5, charging: false }));
        pull(&mut ui);
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(5)));
    }

    #[test]
    fn a_card_that_goes_again_while_its_read_changes_nothing() {
        let mut ui = reading();
        pull(&mut ui);
        assert!(!ui.card_came(MemStorage::no_card(), Came::Same), "not taken");
        assert_eq!((ui.screen(), ui.card_out), (Screen::Reader, true));
    }

    /// A card with two books, the library open on it.
    fn in_library() -> Ui {
        let mut ui = Ui::new(MemStorage::with(&[("/a.txt", b"One."), (BOOK, b"Two."), ("/c.txt", b"Three.")]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        while ui.library_work() {
            ui.library_step();
        }
        rendered(&mut ui);
        ui
    }

    fn listed(ui: &Ui) -> usize {
        ui.library_page.books.len()
    }

    #[test]
    fn the_library_is_listed_again_however_its_reached() {
        for told in [true, false] {
            let swap = |ui: &mut Ui| {
                let card = if told { pull(ui) } else { core::mem::take(ui.storage_mut()) };
                assert!(ui.card_came(card, Came::Same));
            };
            // Back to it from a book, opened from the list or its details.
            for details in [false, true] {
                let mut ui = in_library();
                if details {
                    ui.act(Action::Details(1));
                    rendered(&mut ui);
                }
                ui.act(Action::OpenBook(1));
                rendered(&mut ui);
                assert_eq!(ui.screen(), Screen::Reader);
                swap(&mut ui);
                assert_eq!(ui.screen(), Screen::Reader);
                ui.act(Action::CloseBook);
                rendered(&mut ui);
                assert_eq!((ui.screen(), listed(&ui)), (Screen::Library { page: 0 }, 3), "told {told}, details {details}");
            }
            // Over the open book.
            let mut ui = in_library();
            ui.act(Action::OpenBook(1));
            rendered(&mut ui);
            ui.act(Action::Open(Screen::Library { page: 0 }));
            ui.act(Action::Open(Screen::LibraryPick(Pick::Sort)));
            swap(&mut ui);
            assert_eq!((ui.screen(), listed(&ui)), (Screen::Library { page: 0 }, 3));
        }
        // An error before the pull was noticed.
        let mut ui = in_library();
        let card = core::mem::replace(ui.storage_mut(), MemStorage::no_card());
        ui.act(Action::OpenBook(1));
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::Notice);
        assert!(ui.card_came(card, Came::Same));
        assert_eq!(ui.screen(), Screen::Home);
        assert!(!ui.shelf.row.is_empty());
    }

    #[test]
    fn a_card_that_bounces_loses_nothing() {
        let mut ui = reading();
        let card = pull(&mut ui);
        turn(&mut ui, 5);
        let at = place(&ui);
        let size = ui.settings.size + 4;
        ui.step(super::super::Stepped::Size, 4);
        ui.handle(Event::Key(Key::Home));
        for _ in 0..2 {
            assert!(!ui.card_came(MemStorage::no_card(), Came::Same), "not taken");
            assert!(ui.card_out);
            ui.card_gone();
        }
        assert!(ui.card_came(card, Came::Same));
        assert_eq!(saved_place(ui.storage_mut()), Some(at));
        assert_eq!(Ui::new(core::mem::take(ui.storage_mut())).settings.size, size);
    }

    #[test]
    fn a_history_changed_on_a_pc_counts() {
        const HISTORY: &str = "/.kinda/stats/history.json";
        let nine = Timestamp(9852 * Timestamp::DAY + 9 * Timestamp::HOUR);
        let mut ui = reading();
        ui.set_time(Some(nine));
        ui.sync_session();
        ui.set_time(Some(nine.plus_minutes(2)));
        turn(&mut ui, 1);
        let mut card = pull(&mut ui);
        card.files.insert(HISTORY.into(), br#"{"last_session":9,"minutes":5000,"goal_min":45,"days":[],"books":[]}"#.to_vec());
        assert!(ui.card_came(card, Came::Same));
        ui.set_time(Some(nine.plus_minutes(5)));
        turn(&mut ui, 1);
        ui.handle(Event::Key(Key::Home));
        let stats = Ui::new(core::mem::take(ui.storage_mut())).stats.unwrap();
        assert_eq!(stats.goal_min(), 45);
        assert!(stats.total_minutes() >= 5000, "{}", stats.total_minutes());
    }

    #[test]
    fn typography_changed_on_a_pc_counts() {
        let mut ui = reading();
        turn(&mut ui, 1);
        let mut card = pull(&mut ui);
        progress::update_state(&mut card, |state| (state.size, state.justify) = (Some(40), Some(false))).unwrap();
        assert!(ui.card_came(card, Came::Same));
        rendered(&mut ui);
        assert_eq!((ui.screen(), ui.settings.size, ui.settings.justify), (Screen::Reader, 40, false));
        ui.act(Action::SetHyphenation(!ui.settings.hyphenate));
        ui.flush();
        assert_eq!(Ui::new(core::mem::take(ui.storage_mut())).settings.size, 40);
    }

    #[test]
    fn a_font_picked_without_the_card_is_kept() {
        let family = crate::fonts::families(&mut MemStorage::default()).into_iter().find(|f| f.name == crate::fonts::BUILTIN).unwrap();
        let mut ui = Ui::new(MemStorage::with(&[
            (BOOK, b"Text."),
            ("/.kinda/fonts/Inter.ttf", include_bytes!("../../fonts/Inter-Regular.ttf")),
        ]));
        ui.open_book(BOOK);
        let card_font = crate::fonts::families(ui.storage_mut()).into_iter().find(|f| f.name != crate::fonts::BUILTIN).unwrap();
        ui.pick_font(&card_font);
        rendered(&mut ui);
        assert_eq!(ui.engine().family(), card_font.name);
        // Another font from the card fails without it, and takes the old one along.
        let card = pull(&mut ui);
        let other = crate::fonts::Family { name: "Other".into(), ..card_font.clone() };
        ui.pick_font(&other);
        assert!(ui.card_came(card, Came::Same));
        rendered(&mut ui);
        assert_eq!(ui.engine().family(), card_font.name, "the card's font is back");
        // The built-in one works without it, and stays.
        let card = pull(&mut ui);
        ui.pick_font(&family);
        assert!(ui.card_came(card, Came::Same));
        rendered(&mut ui);
        assert_eq!(ui.engine().family(), crate::fonts::BUILTIN);
        assert_eq!(Ui::new(core::mem::take(ui.storage_mut())).engine().family(), crate::fonts::BUILTIN);
    }
}
