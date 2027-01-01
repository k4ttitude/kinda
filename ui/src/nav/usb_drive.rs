//! The USB drive in the UI: the card goes to a PC, and the UI touches no
//! file from then on. The firmware does the rest (`fw/src/usb.rs`), and
//! restarts Kinda when it's over, so nothing read from the card before the
//! PC had it is ever used, or saved, after.

use super::{Overlay, Refresh, Screen, Ui};
use crate::storage::Storage;

/// Where the USB drive stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    /// Just opened, or no PC has it yet.
    Waiting,
    /// A PC has the card.
    Connected,
    /// The PC ejected the card: Kinda restarts.
    Ejected,
    /// The user left, or pulled the cable: Kinda restarts.
    Closing,
    /// There's no card to share. The UI still has its storage.
    NoCard,
    /// The card failed, or was taken out: Kinda restarts once the user has
    /// read so.
    Failed,
}

impl<S: Storage> Ui<S> {
    /// Whether the user opened the USB drive and the card isn't shared yet.
    /// The firmware then calls `lend_card`, once the screen is drawn.
    pub fn wants_drive(&self) -> bool {
        self.screen() == Screen::UsbDrive(Drive::Waiting) && !self.card_lent
    }

    /// Saves everything, for good: this `Ui` reads and writes no file after
    /// it. Whoever takes the card out of the storage closes it, and hears if
    /// that fails.
    pub fn lend_card(&mut self) {
        self.close_session();
        self.flush();
        self.card_lent = true;
        self.drive_left = false;
    }

    /// The storage, for the firmware to take the card out of.
    pub fn storage_mut(&mut self) -> &mut S {
        &mut self.storage
    }

    /// A card came while there was none: starts over from it, as at a start.
    /// What was set meanwhile in the device settings (the light, controls)
    /// and the status bar stays, and is saved. Typography comes from the
    /// card: nothing notes which of its values changed, so keeping one would
    /// put defaults over all the others.
    pub fn start_over(&mut self, storage: S) {
        let mut new = Self::boxed(storage);
        new.version = self.version;
        new.net = self.net.for_new_card();
        new.power = core::mem::take(&mut self.power);
        (new.now, new.now_set_ms) = (self.now, self.now_set_ms);
        // Putting a card in is an input: the card's own sleep time, perhaps a
        // shorter one, counts from now.
        (new.clock_ms, new.input_ms) = (self.clock_ms, self.clock_ms);
        new.sleep_wanted = self.sleep_wanted;
        new.device = self.device_unsaved.merged(&self.device, new.device);
        new.device_unsaved = self.device_unsaved;
        new.save_device();
        if !self.status_bar_unsaved.is_empty() {
            // Read again, into the changes, the way a late first read is.
            new.status_bar = self.status_bar.clone();
            new.status_bar_unsaved = self.status_bar_unsaved;
            new.status_bar_loaded = false;
            new.save_status_bar();
        }
        new.dictionary.keep_unsaved(core::mem::take(&mut self.dictionary));
        new.save_dictionary();
        new.save_net();
        // It's shown once per level: not seen yet, it has to stay.
        new.overlay = self.overlay.filter(|o| matches!(o, Overlay::LowBattery(_)));
        *self = *new;
    }

    /// Shows where the drive stands.
    pub fn set_drive(&mut self, drive: Drive) {
        // Under the lock screen too, if the power cut failed.
        let shown = self.stack.iter_mut().find(|s| matches!(s, Screen::UsbDrive(_)));
        if let Some(screen) = shown.filter(|s| **s != Screen::UsbDrive(drive)) {
            *screen = Screen::UsbDrive(drive);
            // The sleep time counts from here: the user has yet to read it.
            self.input_ms = self.clock_ms;
            self.mark(Refresh::Screen);
        }
    }

    /// Whether the user left the USB drive since the card was lent.
    pub fn left_drive(&self) -> bool {
        self.drive_left
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::Point;

    use super::{super::tests::*, *};
    use crate::{
        Event, Key,
        nav::{Action, Stub},
        statusbar::{Edge, Edit, Item, Place, SlotId},
        power::Battery,
        storage::MemStorage,
        view::NullTarget,
    };

    type Ui = super::super::Ui<MemStorage>;

    /// Files' second row, and the drive's Stop button.
    const ROW: (i32, i32) = (300, 2 + 48 + 96 + 120 + 60);
    const STOP: (i32, i32) = (342, 1152);
    const BACK: (i32, i32) = (40, 90);

    /// Files, opened from home, then its USB drive row.
    fn opened(mut ui: Ui) -> Ui {
        ui.handle(Event::Key(Key::Home));
        tap(&mut ui, 640, 1165);
        assert_eq!(ui.screen(), Screen::Files);
        tap(&mut ui, ROW.0, ROW.1);
        assert_eq!(ui.screen(), Screen::UsbDrive(Drive::Waiting));
        ui
    }

    fn lent() -> Ui {
        let mut ui = opened(reading());
        rendered(&mut ui);
        ui.lend_card();
        ui
    }

    #[test]
    fn the_files_row_asks_for_the_drive_once() {
        let mut ui = opened(new());
        assert!(ui.wants_drive());
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        ui.lend_card();
        assert!(!ui.wants_drive() && !ui.left_drive());
    }

    #[test]
    fn leaving_before_the_card_is_lent_goes_back() {
        let mut ui = opened(new());
        tap(&mut ui, STOP.0, STOP.1);
        assert_eq!(ui.screen(), Screen::Files);
        assert!(!ui.wants_drive() && !ui.left_drive());
    }

    #[test]
    fn every_way_to_leave_waits_for_the_card() {
        let stop = Event::Tap(Point::new(STOP.0, STOP.1));
        for drive in [Drive::Waiting, Drive::Connected] {
            for event in [stop, Event::Key(Key::Home)] {
                let mut ui = lent();
                ui.set_drive(drive);
                ui.handle(event);
                assert!(ui.left_drive(), "{drive:?} {event:?}");
                assert_eq!(ui.screen(), Screen::UsbDrive(drive), "the screen stays until the firmware has the card");
            }
        }
        let mut ui = lent();
        ui.set_drive(Drive::Failed);
        tap(&mut ui, STOP.0, STOP.1);
        assert!(!ui.left_drive(), "no Stop on this one");
        tap(&mut ui, BACK.0, BACK.1);
        assert!(ui.left_drive());
    }

    #[test]
    fn lending_saves_the_place_first() {
        let mut ui = reading();
        for _ in 0..3 {
            ui.handle(Event::Key(Key::Next));
            rendered(&mut ui);
        }
        let place = ui.reader().unwrap().position();
        let mut ui = opened(ui);
        ui.lend_card();
        let mut restarted = Ui::new(core::mem::take(ui.storage_mut()));
        restarted.open_book("/b.txt");
        assert_eq!(restarted.reader().unwrap().position(), place);
    }

    /// The PC may have changed any file: what this `Ui` remembers is old.
    #[test]
    fn a_lent_card_is_never_written() {
        let mut ui = lent();
        // What the PC did.
        let files = &mut ui.storage_mut().files;
        files.clear();
        files.insert("/.kinda/state.json".into(), b"from the pc".to_vec());
        let theirs = files.clone();

        ui.set_drive(Drive::Connected);
        // The light changes, which is saved when the pull-down closes.
        ui.handle(Event::PullDown);
        ui.handle(Event::Key(Key::VolumeUp));
        ui.handle(Event::PullUp);
        ui.set_battery(Some(Battery { percent: 4, charging: false }));
        assert!(matches!(ui.overlay(), Some(Overlay::LowBattery(_))));
        for key in Key::ALL {
            ui.handle(Event::Key(key));
            ui.handle(Event::KeyHold(key));
            ui.handle(Event::Swipe(crate::input::Swipe::Left));
            ui.handle(Event::LongPress(Point::new(300, 600)));
            rendered(&mut ui);
            ui.work();
            ui.persist();
        }
        ui.flush();
        ui.lock();
        assert!(matches!(ui.lock, Some(super::super::Lock::Art)));
        rendered(&mut ui);
        ui.sleep();
        ui.handle(Event::Key(Key::Home));
        ui.persist();
        assert_eq!(ui.storage_mut().files, theirs);
    }

    #[test]
    fn the_sleep_time_waits_while_a_pc_has_the_card() {
        let mut ui = lent();
        assert!(ui.deadline().is_some(), "waiting for a PC, Kinda sleeps as anywhere");
        ui.set_drive(Drive::Connected);
        assert_eq!(ui.deadline(), None);
        ui.tick(24 * 3_600_000);
        assert!(!ui.wants_sleep());
        ui.handle(Event::KeyHold(Key::Power));
        assert!(ui.wants_sleep(), "holding POWER still sleeps");
    }

    #[test]
    fn an_error_after_a_long_copy_stays_to_be_read() {
        let mut ui = lent();
        ui.set_drive(Drive::Connected);
        ui.tick(3 * 3_600_000);
        ui.set_drive(Drive::Failed);
        ui.tick(3 * 3_600_000 + 1000);
        assert!(!ui.wants_sleep());
        assert!(ui.deadline().is_some(), "but not for ever");
    }

    #[test]
    fn a_new_state_redraws_the_whole_screen_even_under_an_overlay() {
        let mut ui = lent();
        ui.handle(Event::PullDown);
        ui.set_drive(Drive::Connected);
        let Ok(refresh) = ui.render(&mut NullTarget);
        assert_eq!(refresh, Some(Refresh::Screen));
        ui.set_drive(Drive::Connected);
        let Ok(refresh) = ui.render(&mut NullTarget);
        assert_eq!(refresh, None, "nothing changed");
    }

    #[test]
    fn without_a_card_the_ui_goes_on() {
        let mut ui = opened(new());
        ui.set_drive(Drive::NoCard);
        assert!(!ui.wants_drive());
        tap(&mut ui, BACK.0, BACK.1);
        assert_eq!(ui.screen(), Screen::Files);
        tap(&mut ui, ROW.0, ROW.1);
        assert!(ui.wants_drive(), "it can be tried again");
    }

    #[test]
    fn a_card_that_comes_later_is_read_as_at_a_start() {
        // A card with a book in progress and settings of its own.
        let mut ui = reading();
        ui.act(super::super::Action::SetSleepAfter(5));
        ui.handle(Event::Key(Key::Home));
        let card = core::mem::take(ui.storage_mut());

        // Kinda starts without one, runs for 9 minutes, and gets the light set.
        let mut ui = Ui::new(MemStorage::default());
        assert!(ui.shelf.current.is_none());
        ui.set_version("1.2.3");
        ui.set_battery(Some(Battery { percent: 60, charging: false }));
        ui.handle(Event::PullDown);
        ui.handle(Event::Key(Key::VolumeUp));
        ui.handle(Event::PullUp);
        ui.tick(9 * 60_000);
        let light = ui.light();
        ui.device_unsaved.brightness = true;

        ui.start_over(card);
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(ui.shelf.current.as_ref().map(|r| r.path.as_str()), Some("/b.txt"));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!((ui.version, ui.battery().map(|b| b.percent)), (Some("1.2.3"), Some(60)));
        ui.tick(9 * 60_000 + 1);
        assert!(!ui.wants_sleep(), "idle for longer than this card's sleep time");
        assert_eq!(ui.device.power.sleep_after_min, 5, "the card's own settings");
        assert_eq!(ui.light().brightness, light.brightness, "and what was set meanwhile");
        let restarted = Ui::new(core::mem::take(ui.storage_mut()));
        assert_eq!(restarted.light().brightness, light.brightness, "saved");
    }

    #[test]
    fn a_status_bar_edit_from_before_the_card_is_kept_and_saved() {
        const PATH: &str = "/.kinda/statusbar.conf";
        let card = MemStorage::with(&[(PATH, b"top: right=clock\nbottom: left=chapter_title right=book_percent\n")]);
        let (top, bottom) = (SlotId { edge: Edge::Top, place: Place::Left }, SlotId { edge: Edge::Bottom, place: Place::Left });
        // Without a card no write works.
        let mut ui = Ui::new(MemStorage { fail_writes: true, ..MemStorage::default() });
        let item = ui.status_bar.offered(top).next().unwrap();
        ui.act(Action::EditBar(Edit::Add(top, item)));
        ui.persist();
        assert!(!ui.status_bar_unsaved.is_empty());
        let edited = ui.status_bar.items(top).to_vec();

        ui.start_over(card);
        assert!(ui.status_bar_unsaved.is_empty(), "saved");
        let again = Ui::new(core::mem::take(ui.storage_mut()));
        for ui in [&ui, &again] {
            assert_eq!(ui.status_bar.items(top), edited, "what was edited");
            assert_eq!(ui.status_bar.items(bottom), [Item::ChapterTitle], "what the card had");
        }
    }

    #[test]
    fn a_low_battery_warning_stays_until_its_read() {
        let mut ui = new();
        ui.set_battery(Some(Battery { percent: 5, charging: false }));
        assert!(matches!(ui.overlay(), Some(Overlay::LowBattery(5))));
        ui.start_over(MemStorage::default());
        assert!(matches!(ui.overlay(), Some(Overlay::LowBattery(5))));
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Boot));
        assert_eq!(ui.overlay(), None);
    }

    #[test]
    fn settings_still_says_browser_transfer_is_coming() {
        let mut ui = new();
        ui.act(super::super::Action::Open(Screen::Stub(Stub::FileTransfer)));
        assert!(!ui.wants_drive());
    }
}
