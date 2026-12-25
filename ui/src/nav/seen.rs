//! What the user saw when they touched the screen. The firmware and the
//! emulator take a `Seen` after each draw and check queued events against one:
//!
//! - After a change the user made, the one of the new screen: they expect it,
//!   and quick taps that follow, while the panel still shows it, count.
//! - After a change that came by itself (the dictionary's answer, a card, a
//!   dialog), the one from before it: a touch during the panel update still
//!   aimed at what was there.
//!   What comes after the "Loading" popup counts as this too: the popup was
//!   all there was to see.

use super::{Overlay, Screen, Ui};
use crate::{input::Event, reader::Position, storage::Storage};

/// What was on the panel after a draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    screen: Screen,
    /// What's over it, but for toasts: nothing aims at those. An input takes
    /// one away and does what it does (`Ui::handle`).
    overlay: Option<Overlay>,
    /// A popup was up (`Ui::modal`).
    modal: bool,
    /// The page of the open book, while holding a word looks it up.
    place: Option<Position>,
}

impl Seen {
    /// Whether the same screen is up in `now`, whatever its page: what a
    /// finger that's down aims at.
    #[must_use]
    pub fn same_screen(&self, now: &Seen) -> bool {
        (self.screen, self.overlay, self.modal) == (now.screen, now.overlay, now.modal)
    }

    /// Why `event`, made while this was shown, no longer counts in `now`;
    /// `None` if it does. A touch would hit something never shown once the
    /// screen changed. A long press looks up the word there, so it also needs
    /// its page (a hold on blank space is dropped with it). Taps go on over a page turn: turning several pages quickly
    /// is several of them. Keys and swipes aim at nothing, and always count.
    #[must_use]
    pub fn drops(&self, now: &Seen, event: Event) -> Option<&'static str> {
        match event {
            Event::Tap(_) | Event::LongPress(_) if !self.same_screen(now) => Some("the screen or overlay changed"),
            Event::LongPress(_) if self.place != now.place => Some("the page turned"),
            Event::Tap(_) | Event::LongPress(_) | Event::LongPressEnd | Event::Key(_) | Event::KeyHold(_) | Event::Swipe(_) | Event::PullDown | Event::PullUp => None,
        }
    }
}

impl<S: Storage> Ui<S> {
    /// What the last draw showed. Take it right after drawing, before any
    /// input is handled.
    pub fn seen(&self) -> Seen {
        let overlay = self.overlay().filter(|overlay| match overlay {
            Overlay::LowBattery(_) | Overlay::Frontlight => true,
            Overlay::Charging(_) | Overlay::CardOut => false,
        });
        let place = self.reader().filter(|_| !self.dictionary.is_off()).map(crate::reader::Reader::position);
        Seen { screen: self.screen(), overlay, modal: self.modal(), place }
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::Point;

    use super::{super::tests::*, *};
    use crate::{
        Key,
        dict::tests::ENGLISH,
        input::Swipe,
        nav::{Action, lookup::Body},
        storage::MemStorage,
    };

    type Ui = super::super::Ui<MemStorage>;

    /// Draws, then handles `events` as the firmware does those that queued
    /// while the user saw that, and says which were dropped.
    fn queued(ui: &mut Ui, events: &[Event]) -> alloc::vec::Vec<bool> {
        rendered(ui);
        let seen = ui.seen();
        aimed(ui, seen, events)
    }

    /// Handles `events`, aimed at what `seen` says.
    fn aimed(ui: &mut Ui, seen: Seen, events: &[Event]) -> alloc::vec::Vec<bool> {
        let mut one = |&event: &Event| {
            let drops = seen.drops(&ui.seen(), event).is_some();
            if !drops {
                ui.handle(event);
            }
            drops
        };
        events.iter().map(&mut one).collect()
    }

    const WORD: Event = Event::LongPress(Point::new(342, 600));
    const NEXT: Event = Event::Key(Key::Next);

    #[test]
    fn a_word_is_looked_up_only_on_the_page_that_was_shown() {
        let mut ui = reading_with(&ENGLISH);
        assert_eq!(queued(&mut ui, &[NEXT, WORD]), [false, true]);
        assert_eq!(ui.screen(), Screen::Reader, "the turn counts, the word on the page before doesn't");
        // Turned there and back: it's the page that was shown.
        assert_eq!(queued(&mut ui, &[NEXT, Event::Key(Key::Prev), WORD]), [false, false, false]);
        assert!(matches!(ui.screen(), Screen::Lookup { .. }));
    }

    #[test]
    fn touches_aimed_at_a_panel_that_changed_are_dropped() {
        let mut ui = reading_with(&ENGLISH);
        let tap = Event::Tap(Point::new(342, 1190));
        assert_eq!(queued(&mut ui, &[WORD, tap, WORD]), [false, true, true], "the panel came up under them");
        assert!(ui.lookup().is_some());
    }

    #[test]
    fn touches_while_the_answer_is_drawn_aimed_at_the_progress() {
        let files = super::super::lookup::big_dictionary();
        let mut ui = reading_with(&files.iter().map(|(p, d)| (*p, d.as_slice())).collect::<alloc::vec::Vec<_>>());
        ui.handle(WORD);
        rendered(&mut ui);
        let before = ui.seen();
        while matches!(ui.lookup().unwrap().body, Body::Building { .. }) {
            assert!(before.same_screen(&ui.seen()), "its own progress is no other panel");
            assert!(ui.work());
            rendered(&mut ui);
        }
        let tap = Event::Tap(Point::new(640, 1000));
        assert_eq!(aimed(&mut ui, before, &[tap, WORD, Event::Key(Key::Home)]), [true, true, false]);
        assert_eq!(ui.screen(), Screen::Home, "a key aims at nothing");
    }

    #[test]
    fn toasts_and_an_off_dictionary_drop_nothing() {
        let mut ui = reading_with(&ENGLISH);
        rendered(&mut ui);
        let before = ui.seen();
        ui.show(Overlay::Charging(50), Some(10));
        assert!(before.same_screen(&ui.seen()), "a toast comes");
        let with_toast = ui.seen();
        ui.tick(10);
        assert_eq!(ui.overlay(), None);
        assert!(with_toast.same_screen(&ui.seen()), "and goes by itself");
        ui.show(Overlay::LowBattery(5), None);
        assert!(!before.same_screen(&ui.seen()), "a dialog takes touches");
        ui.act(Action::CloseOverlay);
        // Off: a hold runs its area's command, on any page.
        ui.act(Action::PickDictionary(None));
        assert_eq!(queued(&mut ui, &[NEXT, WORD]), [false, false]);
    }

    #[test]
    fn quick_page_taps_keys_and_swipes_all_count() {
        let mut ui = reading();
        let right = Event::Tap(Point::new(640, 600));
        let start = ui.reader().unwrap().position();
        assert_eq!(queued(&mut ui, &[right, right]), [false, false]);
        assert_ne!(ui.reader().unwrap().position(), start);
        assert_eq!(queued(&mut ui, &[Event::PullUp, NEXT, Event::Swipe(Swipe::Left)]), [false; 3], "over a menu that came up");
    }
}
