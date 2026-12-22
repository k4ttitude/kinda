//! The status bar config: read at start, changed by the settings screens,
//! and kept in `/.kinda/statusbar.conf`. The reader page, `prerender` and
//! the clock wake all read `Ui::status_bar`, so a change here reaches them.

use super::{Action, Refresh, Screen, Ui};
use crate::{
    statusbar::{Changes, Config, Edit, Loaded, Toward},
    storage::Storage,
};

impl<S: Storage> Ui<S> {
    /// Reads the status bar config if no read has worked yet. What the user
    /// changed meanwhile stays; the rest comes from the card. Returns
    /// whether `status_bar` now holds what the card does.
    pub(super) fn load_status_bar(&mut self) -> bool {
        if !self.status_bar_loaded
            && let Ok(Loaded { config, whole }) = Config::load(&mut self.storage)
        {
            self.status_bar.merge(config, self.status_bar_unsaved);
            self.status_bar_bad_file = !whole;
            self.status_bar_loaded = true;
        }
        self.status_bar_loaded
    }

    /// Writes the status bar config if it changed, unless the card's still
    /// can't be read: then the file is kept. A failed read or write tries
    /// again at the next `persist` or `flush`.
    pub(super) fn save_status_bar(&mut self) {
        if self.status_bar_unsaved.is_empty() || !self.load_status_bar() {
            return;
        }
        if self.status_bar_bad_file {
            if Config::keep_bad(&mut self.storage).is_err() {
                return;
            }
            self.status_bar_bad_file = false;
        }
        if self.status_bar.save(&mut self.storage).is_ok() {
            self.status_bar_unsaved = Changes::default();
        }
    }

    /// Makes one change to the status bar config and goes on to the screen
    /// that shows it. `persist` saves it once the panel has.
    pub(super) fn edit_bar(&mut self, edit: Edit) {
        // A pick goes back, also when it's the width already set.
        let picking = matches!(self.screen(), Screen::StatusWidth { .. });
        if !self.status_bar.apply(edit) {
            if picking {
                self.act(Action::Back);
            }
            return;
        }
        self.status_bar_unsaved.note(edit);
        // After a failed read, take the rest from the card before the draw.
        self.load_status_bar();
        match edit {
            Edit::Add(..) | Edit::Remove(..) => self.act(Action::Back),
            Edit::Style(..) if picking => self.act(Action::Back),
            Edit::Move(slot, index, toward) => {
                // Follow the item to its new place.
                let index = match toward {
                    Toward::Left => index.saturating_sub(1),
                    Toward::Right => index.saturating_add(1),
                };
                if let Some(top @ Screen::StatusItem { .. }) = self.stack.last_mut() {
                    *top = Screen::StatusItem { slot, index };
                }
                self.mark(Refresh::Partial);
            }
            // The page drawn ahead shows the old bar: `mark` drops it.
            Edit::Shown(..) | Edit::TextSize(..) | Edit::Separators(..) | Edit::Style(..) => self.mark(Refresh::Partial),
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::{super::tests::*, *};
    use crate::{
        Key,
        input::Event,
        stats::Timestamp,
        statusbar::{DEFAULT, Edge, Item, MAX_SLOT_ITEMS, Place, SlotId, TextSize},
        storage::{MemStorage, StorageError},
    };

    type Ui = super::super::Ui<MemStorage>;

    const PATH: &str = "/.kinda/statusbar.conf";
    /// The preview box ends here, and a slot's or an item's rows start.
    const ROWS_Y: i32 = 2 + 48 + 96 + 274;
    const TOP_RIGHT: SlotId = SlotId { edge: Edge::Top, place: Place::Right };

    fn tap_row(ui: &mut Ui, top: i32, row: i32) {
        tap(ui, 300, top + row * 96 + 48);
    }

    fn config(text: &str) -> Config {
        text.parse().expect("the test's config parses")
    }

    /// What a cold boot shows from this card, once the last change is on it.
    fn restarted(ui: &mut Ui) -> Ui {
        ui.flush();
        Ui::new(core::mem::take(&mut ui.storage))
    }

    #[test]
    fn every_slot_takes_several_items_by_touch_and_keeps_them_after_a_restart() {
        let mut ui = Ui::new(MemStorage::with(&[(PATH, b"# Kinda status bar\n")]));
        for edge in Edge::ALL {
            for (place_row, place) in (0..).zip(Place::ALL) {
                let slot = SlotId { edge, place };
                ui.act(Action::Open(Screen::StatusBar { page: 0 }));
                if edge == Edge::Bottom {
                    ui.handle(Event::Key(Key::Next));
                }
                // Under the group title: Show, Text size, Separators, the slots.
                tap_row(&mut ui, ROWS_Y + 64, 3 + place_row);
                assert_eq!(ui.screen(), Screen::StatusSlot(slot));
                for held in 0..3 {
                    // The Add row sits under the items.
                    tap_row(&mut ui, ROWS_Y, held);
                    assert_eq!(ui.screen(), Screen::StatusAdd { slot, page: 0 });
                    tap_row(&mut ui, 146, 0);
                    assert_eq!(ui.screen(), Screen::StatusSlot(slot));
                }
                assert_eq!(ui.status_bar.items(slot), [Item::Clock, Item::Date, Item::Battery], "{slot:?}");
                ui.home();
            }
        }
        let kept = ui.status_bar.clone();
        assert_eq!(restarted(&mut ui).status_bar, kept);
    }

    #[test]
    fn items_move_and_go_by_touch() {
        let mut ui = Ui::new(MemStorage::with(&[(PATH, b"top: right=clock,date,page")]));
        ui.act(Action::Open(Screen::StatusSlot(TOP_RIGHT)));
        tap_row(&mut ui, ROWS_Y, 0);
        assert_eq!(ui.screen(), Screen::StatusItem { slot: TOP_RIGHT, index: 0 });
        rendered(&mut ui);
        tap_row(&mut ui, ROWS_Y, 0);
        assert_eq!((ui.screen(), rendered(&mut ui)), (Screen::StatusItem { slot: TOP_RIGHT, index: 0 }, None), "already first");
        // Twice right: the screen follows the clock to the end.
        tap_row(&mut ui, ROWS_Y, 1);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        tap_row(&mut ui, ROWS_Y, 1);
        assert_eq!(ui.screen(), Screen::StatusItem { slot: TOP_RIGHT, index: 2 });
        assert_eq!(ui.status_bar, config("top: right=date,page,clock"));
        tap_row(&mut ui, ROWS_Y, 2);
        assert_eq!(ui.screen(), Screen::StatusSlot(TOP_RIGHT));
        assert_eq!(ui.status_bar, config("top: right=date,page"));
        assert_eq!(restarted(&mut ui).status_bar, config("top: right=date,page"));
    }

    #[test]
    fn a_progress_bar_takes_its_thickness_and_track_by_touch() {
        let mut ui = Ui::new(MemStorage::with(&[(PATH, b"top: right=progress_bar")]));
        ui.act(Action::Open(Screen::StatusItem { slot: TOP_RIGHT, index: 0 }));
        tap(&mut ui, 600, ROWS_Y + 48);
        assert_eq!(ui.status_bar, config("top: right=progress_bar(thick)"));
        tap_row(&mut ui, ROWS_Y, 1);
        assert_eq!(restarted(&mut ui).status_bar, config("top: right=progress_bar(thick/track)"));
    }

    #[test]
    fn a_progress_bar_takes_its_max_width_by_touch() {
        let mut ui = Ui::new(MemStorage::with(&[(PATH, b"top: right=progress_bar(thin/track)")]));
        let item = Screen::StatusItem { slot: TOP_RIGHT, index: 0 };
        ui.act(Action::Open(item));
        // 60%, then 60% again: both go back to the bar's screen.
        for _ in 0..2 {
            tap_row(&mut ui, ROWS_Y, 2);
            assert_eq!(ui.screen(), Screen::StatusWidth { slot: TOP_RIGHT, index: 0 });
            tap_row(&mut ui, 146, 1);
            assert_eq!(ui.screen(), item);
            assert_eq!(ui.status_bar, config("top: right=progress_bar(thin/track/60%)"));
        }
        ui.flush();
        assert_eq!(Config::load(&mut ui.storage).map(|l| l.config), Ok(config("top: right=progress_bar(thin/track/60%)")));
        // 100% takes the width out again.
        tap_row(&mut ui, ROWS_Y, 2);
        tap_row(&mut ui, 146, 5);
        assert_eq!(ui.status_bar, config("top: right=progress_bar(thin/track)"));
        assert_eq!(restarted(&mut ui).status_bar, config("top: right=progress_bar(thin/track)"));
    }

    #[test]
    fn each_bar_has_its_own_settings_and_they_survive_a_restart() {
        let mut ui = new();
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        rendered(&mut ui);
        tap_row(&mut ui, ROWS_Y + 64, 0); // Show
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        tap(&mut ui, 600, ROWS_Y + 64 + 96 + 48); // L
        ui.handle(Event::Key(Key::Next));
        tap_row(&mut ui, ROWS_Y + 64, 2); // Separators
        let ui = restarted(&mut ui);
        let (top, bottom) = (ui.status_bar.bar(Edge::Top), ui.status_bar.bar(Edge::Bottom));
        assert_eq!((top.shown(), top.text_size(), top.separators()), (false, TextSize::Large, false));
        assert_eq!((bottom.shown(), bottom.text_size(), bottom.separators()), (true, TextSize::Medium, true));
        assert_eq!(top.items(Place::Left), [Item::BookTitle], "a hidden bar keeps its items");
    }

    #[test]
    fn the_page_keys_turn_the_pages_of_the_item_picker() {
        let mut ui = Ui::new(MemStorage::with(&[(PATH, b"top: left=clock")]));
        let slot = SlotId { edge: Edge::Bottom, place: Place::Left };
        ui.act(Action::Open(Screen::StatusAdd { slot, page: 0 }));
        for _ in 0..2 {
            ui.handle(Event::Key(Key::Next));
            assert_eq!(ui.screen(), Screen::StatusAdd { slot, page: 1 });
        }
        // The 14th item, the fourth on page 2.
        tap_row(&mut ui, 146, 3);
        assert_eq!(ui.status_bar, config("top: left=clock\nbottom: left=progress_bar"));
    }

    #[test]
    fn a_change_reaches_the_reader_page_and_drops_the_page_drawn_ahead() {
        let mut ui = reading();
        let before = full_frame(&ui);
        let mut spare = Pixels::new();
        let Ok(true) = ui.prerender(&mut spare) else { panic!("the next page is drawn ahead") };
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::StatusBar { page: 1 }));
        ui.act(Action::EditBar(Edit::Shown(Edge::Bottom, false)));
        ui.act(Action::Back);
        ui.act(Action::Menu(false));
        rendered(&mut ui);
        assert!(full_frame(&ui).0 != before.0, "the page shows no bottom bar");
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        // Drawn ahead with the new bar, it's the page the turn shows.
        rendered(&mut ui);
        let Ok(true) = ui.prerender(&mut spare) else { panic!("the next page is drawn ahead") };
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), Some(Refresh::Turn));
        assert!(full_frame(&ui).0 == spare.0);
    }

    #[test]
    fn adding_the_clock_starts_its_wake_and_removing_it_stops_it() {
        let mut ui = reading();
        ui.set_time(Some(Timestamp(30)));
        ui.status_bar = config("top: left=book_title");
        rendered(&mut ui);
        assert_eq!(ui.bar_clock_deadline(), None);
        assert!(!ui.status_bar.shows_battery());
        for item in [Item::Clock, Item::BatteryPercent] {
            ui.act(Action::Open(Screen::StatusAdd { slot: TOP_RIGHT, page: 0 }));
            ui.act(Action::EditBar(Edit::Add(TOP_RIGHT, item)));
        }
        assert_eq!(ui.screen(), Screen::Reader);
        assert_eq!(ui.bar_clock_deadline(), Some(30_000));
        assert!(ui.status_bar.shows_battery());
        ui.act(Action::Open(Screen::StatusItem { slot: TOP_RIGHT, index: 0 }));
        ui.act(Action::EditBar(Edit::Remove(TOP_RIGHT, 0)));
        assert_eq!(ui.bar_clock_deadline(), None);
    }

    #[test]
    fn a_failed_read_never_leads_to_writing_over_the_file() {
        let file = "top: size=large left=page";
        let card = MemStorage::with(&[(PATH, file.as_bytes())]);
        let mut ui = super::super::Ui::new(FailRead(card, PATH.into()));
        assert_eq!(ui.status_bar, config(DEFAULT));
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        ui.act(Action::EditBar(Edit::Separators(Edge::Top, true)));
        ui.flush();
        assert_eq!(ui.storage.0.files.get(PATH).map(Vec::as_slice), Some(file.as_bytes()), "still unreadable: kept");
        // Readable again: the change goes over the card's config, not the default.
        ui.storage.1.clear();
        ui.flush();
        assert_eq!(ui.status_bar, config("top: size=large separators=on left=page"));
        assert_eq!(Config::load(&mut ui.storage), Ok(Loaded { config: ui.status_bar.clone(), whole: true }));
    }

    #[test]
    fn a_failed_write_keeps_the_file_and_tries_again() {
        let file = b"top: left=page".as_slice();
        let mut ui = Ui::new(MemStorage::with(&[(PATH, file)]));
        ui.storage.fail_writes = true;
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        ui.act(Action::EditBar(Edit::Separators(Edge::Top, true)));
        ui.persist();
        assert_eq!(ui.storage.files.get(PATH).map(Vec::as_slice), Some(file));
        ui.storage.fail_writes = false;
        ui.persist();
        assert_eq!(Ui::new(core::mem::take(&mut ui.storage)).status_bar, config("top: separators=on left=page"));
    }

    #[test]
    fn a_line_that_didnt_parse_is_kept_aside_before_the_first_save() {
        let file = b"top: size=large left=page,date right=clok\nbottom: left=page".as_slice();
        let mut ui = Ui::new(MemStorage::with(&[(PATH, file)]));
        ui.storage.fail_writes = true;
        ui.act(Action::Open(Screen::StatusBar { page: 1 }));
        ui.act(Action::EditBar(Edit::Shown(Edge::Bottom, false)));
        ui.persist();
        assert_eq!(ui.storage.files.get(PATH).map(Vec::as_slice), Some(file), "no copy, no save");
        ui.storage.fail_writes = false;
        ui.persist();
        assert_eq!(ui.storage.files.get("/.kinda/statusbar.conf.bad").map(Vec::as_slice), Some(file));
        // Only once: a later save must not replace the copy with a good file.
        ui.act(Action::EditBar(Edit::Shown(Edge::Bottom, true)));
        ui.persist();
        assert_eq!(ui.storage.files.get("/.kinda/statusbar.conf.bad").map(Vec::as_slice), Some(file));
        assert_eq!(restarted(&mut ui).status_bar.bar(Edge::Bottom), config("bottom: left=page").bar(Edge::Bottom));
    }

    #[test]
    fn moving_an_item_saves_once_its_screen_is_left() {
        let file = b"top: right=clock,date,page".as_slice();
        let mut ui = Ui::new(MemStorage::with(&[(PATH, file)]));
        ui.act(Action::Open(Screen::StatusSlot(TOP_RIGHT)));
        ui.act(Action::Open(Screen::StatusItem { slot: TOP_RIGHT, index: 0 }));
        ui.act(Action::EditBar(Edit::Move(TOP_RIGHT, 0, Toward::Right)));
        ui.persist();
        assert_eq!(ui.storage.files.get(PATH).map(Vec::as_slice), Some(file));
        ui.act(Action::Back);
        ui.persist();
        assert_eq!(Ui::new(core::mem::take(&mut ui.storage)).status_bar, config("top: right=date,clock,page"));
    }

    #[test]
    fn opening_the_settings_tries_a_failed_read_again() {
        let card = MemStorage::with(&[(PATH, b"top: left=page")]);
        let mut ui = super::super::Ui::new(FailRead(card, PATH.into()));
        assert_eq!(Config::load(&mut ui.storage), Err(StorageError::Io));
        ui.storage.1.clear();
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        assert_eq!(ui.status_bar, config("top: left=page"));
    }

    #[test]
    fn starting_and_looking_writes_nothing() {
        let mut ui = Ui::new(MemStorage::with(&[(PATH, b"top: nonsense")]));
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        ui.flush();
        assert_eq!(ui.storage.files.get(PATH).map(Vec::as_slice), Some(b"top: nonsense".as_slice()));
    }

    /// Every settings screen, with full and empty slots, ends above the
    /// bottom of the screen.
    #[test]
    fn the_screens_fit() {
        use crate::{screens, view::{Frame, NullTarget}};
        let mut ui = new();
        let full = SlotId { edge: Edge::Top, place: Place::Left };
        while let Some(item) = ui.status_bar.offered(full).last() {
            assert!(ui.status_bar.apply(Edit::Add(full, item)));
        }
        assert_eq!(ui.status_bar.items(full).len(), MAX_SLOT_ITEMS);
        let empty = SlotId { edge: Edge::Top, place: Place::Center };
        let progress = ui.status_bar.items(full).iter().position(|i| matches!(i, Item::ProgressBar(_))).expect("added");
        let progress = u8::try_from(progress).expect("at most 7 items");
        for screen in [
            Screen::StatusBar { page: 0 },
            Screen::StatusBar { page: 1 },
            Screen::StatusSlot(full),
            Screen::StatusSlot(empty),
            Screen::StatusItem { slot: full, index: 0 },
            Screen::StatusItem { slot: full, index: progress },
            Screen::StatusItem { slot: empty, index: 200 },
            Screen::StatusWidth { slot: full, index: progress },
            Screen::StatusWidth { slot: full, index: 200 },
            Screen::StatusAdd { slot: empty, page: 0 },
            Screen::StatusAdd { slot: empty, page: 1 },
        ] {
            let mut target = NullTarget;
            let mut frame = Frame::draw(&mut target);
            screens::build(screen, &ui.ctx(), &mut frame);
            assert!(frame.rest().size.height > 0, "{screen:?} overflows");
        }
    }
}
