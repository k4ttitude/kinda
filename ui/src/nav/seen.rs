//! What the user saw when they touched the screen. Input that queues up
//! during a panel update aims at what was shown before it, so the firmware
//! and the emulator take a `Seen` right after each draw and check queued
//! events against it.

use super::{Overlay, Screen, Ui};
use crate::{input::Event, reader::Position, storage::Storage};

/// What was on the panel after a draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    screen: Screen,
    overlay: Option<Overlay>,
    /// A popup was up (`Ui::modal`).
    modal: bool,
    /// The page of the open book.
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
    /// its page. Taps go on over a page turn: turning several pages quickly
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
        Seen { screen: self.screen(), overlay: self.overlay(), modal: self.modal(), place: self.reader().map(crate::reader::Reader::position) }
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

    /// Handles `events` as the firmware does those that queued during one
    /// update, and says which were dropped.
    fn queued(ui: &mut Ui, events: &[Event]) -> alloc::vec::Vec<bool> {
        rendered(ui);
        let seen = ui.seen();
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
        // Its answer in place of the progress is another panel, too.
        let before = ui.seen();
        let held = ui.lookup().map(|l| l.title.clone());
        ui.act(Action::CloseLookup);
        ui.handle(WORD);
        assert_eq!(ui.lookup().map(|l| l.title.clone()), held);
        assert!(!before.same_screen(&ui.seen()), "the same word again, but a new panel");
        assert!(!matches!(ui.lookup().unwrap().body, Body::Building { .. }));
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
