//! A card that is taken out or put in while Kinda runs. The firmware
//! notices (`check_card` in `fw/src/main.rs`) and mounts it again: what was
//! read from it before may be old by then.
//!
//! While the card is out, reading goes on as far as the open chapter goes,
//! and what couldn't be saved waits in memory. Every other screen goes to
//! Home, which says there's no card.

use alloc::string::String;

use super::{DeviceChanges, Overlay, Refresh, Screen, Ui, save_settings};
use crate::{
    device::Device,
    reader::{OpenError, progress},
    screens::{LibraryPage, RowState, Shelf},
    statusbar::Changes,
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
    /// back before `card_gone`.
    pub fn card_came(&mut self, mut storage: S, came: Came) {
        let was_out = core::mem::take(&mut self.card_out);
        match came {
            Came::First => return self.start_over(storage),
            Came::Other => {
                // Nothing that belongs to the old card goes to this one.
                self.device_unsaved = DeviceChanges::NONE;
                self.status_bar_unsaved = Changes::default();
                return self.start_over(storage);
            }
            Came::Same => {}
        }
        let same_book = self.reader.as_ref().map(|r| r.book().is_unchanged(&mut storage));
        if self.reading() {
            match same_book {
                Some(Ok(true)) => {
                    self.storage = storage;
                    return self.go_on();
                }
                Some(Err(StorageError::NoCard)) => {
                    // Out again: the firmware notices that too.
                    self.storage = storage;
                    self.card_out = true;
                    return;
                }
                // Changed, deleted or unreadable: the open pages and the
                // place in them mean nothing any more.
                _ => {}
            }
        } else if !was_out && !matches!(self.screen(), Screen::Home | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. }) {
            // Gone for a moment only, and nothing on screen is from it.
            self.storage = storage;
            return self.go_on();
        }
        let now = self.now();
        if let (Some(reader), Some(Ok(true))) = (&mut self.reader, same_book) {
            #[expect(clippy::let_underscore_must_use, reason = "The card failed again: nowhere left to save it.")]
            let _ = reader.save(&mut storage, true, now);
        }
        if let Some(stats) = &mut self.stats {
            // Ends what's open and saves what isn't yet.
            stats.record(StatsEvent::Sleeping { at: now }, &mut storage);
        }
        if self.typography_unsaved {
            let (settings, render, ruled) = (self.settings, self.render, self.ruled);
            #[expect(clippy::let_underscore_must_use, reason = "As above.")]
            let _ = progress::update_state(&mut storage, |state| save_settings(state, &settings, render, ruled));
        }
        self.start_over(storage);
    }

    /// Goes on where the user is, with the same card mounted again: saves
    /// what waited, and takes over what changed on the card meanwhile.
    fn go_on(&mut self) {
        if self.overlay == Some(Overlay::CardOut) {
            self.close_overlay();
        }
        // Listed again when home or the library shows.
        self.library = None;
        if let Ok(card) = Device::load(&mut self.storage) {
            self.device = self.device_unsaved.merged(&self.device, card);
            self.device_loaded = true;
        }
        self.save_device();
        let bars = self.status_bar.clone();
        self.status_bar_loaded = false;
        self.load_status_bar();
        self.save_status_bar();
        if self.status_bar != bars {
            self.mark(Refresh::Screen);
        }
        self.save_typography();
        self.record_turns();
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec::Vec};

    use super::{super::tests::*, *};
    use crate::{
        Event, Key,
        nav::Action,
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
            ui.card_came(card, Came::Same);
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
        ui.card_came(card, Came::Same);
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
        ui.card_came(card, Came::Same);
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
        ui.card_came(card, Came::Same);
        let Ok(refresh) = ui.render(&mut NullTarget);
        assert_eq!((refresh, ui.screen(), place(&ui)), (None, Screen::Reader, at));

        // Nor on a settings screen; the books are listed again after it.
        ui.handle(Event::Key(Key::Home));
        ui.act(Action::Open(Screen::Settings));
        rendered(&mut ui);
        let mut card = core::mem::take(ui.storage_mut());
        card.files.insert("/new.txt".into(), b"hello".to_vec());
        ui.card_came(card, Came::Same);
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
            ui.card_came(card, Came::Same);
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
        ui.card_came(card, Came::Same);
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

        ui.card_came(card, Came::Same);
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
        ui.card_came(card, Came::Same);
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
        ui.card_came(card, Came::Same);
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
        ui.card_came(other, Came::Other);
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
        ui.card_came(MemStorage::no_card(), Came::Same);
        assert_eq!((ui.screen(), ui.card_out), (Screen::Reader, true));
    }
}
