//! The next page drawn ahead of its turn (page turn plan, step 4). Between
//! inputs the firmware asks `Ui::prerender` to draw the page a forward turn
//! would show into a spare buffer. When the turn comes, `take_prerendered`
//! says whether that buffer still holds exactly the frame `render` would
//! draw; then the firmware swaps buffers instead of drawing (50 to 85 ms on
//! the device).
//!
//! The spare frame is keyed on what the reader page's pixels depend on: the
//! book, the chapter, the page, a style counter that every `mark` bumps
//! (settings, fonts, jumps, any other screen), the battery when the status
//! bar shows it, and the minute (or the day) when it shows the clock (or
//! the date). Menus, go to and overlays use the marks that don't
//! bump, so opening and closing them keeps the spare frame.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{Refresh, Screen, Ui};
use crate::{power::Battery, reader::Reader, screens, stats::Pace, statusbar, storage::Storage, view::Frame};


/// What a reader frame shows. Two frames with equal keys have the same
/// pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PageKey {
    /// FNV-1a of the book's path: cheaper to keep than the path itself.
    book: u64,
    style: u32,
    chapter: u32,
    page: usize,
    /// `None` when the bar doesn't show it, so a reading doesn't count.
    battery: Option<Battery>,
    /// `Ui::bar_clock`: the minute or the day the bar's clock shows, `None`
    /// when it shows neither, so a page drawn ahead lasts across minutes.
    clock: Option<u64>,
    /// What the bar's time left is worked out from.
    pace: Option<Pace>,
}

impl PageKey {
    /// The key of `reader`'s page `page` in its open chapter.
    fn new(reader: &Reader, page: usize, style: u32, battery: Option<Battery>, bar_shows_battery: bool, clock: Option<u64>, pace: Option<Pace>) -> Self {
        Self {
            book: fnv1a(reader.book().path.as_bytes()),
            style,
            chapter: reader.position().chapter,
            page,
            battery: battery.filter(|_| bar_shows_battery),
            clock,
            pace,
        }
    }
}

/// The 64-bit FNV-1a hash: a book path is a few dozen bytes, hashed once
/// per prerender and once per turn.
fn fnv1a(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    bytes.iter().fold(OFFSET, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(PRIME))
}

impl<S: Storage> Ui<S> {
    /// The key of the open reader's page `page`, as the reader screen would
    /// draw it now. `None` unless the reader page is on top with nothing
    /// over it, nothing waiting to lay the book out again and no job behind
    /// the "Loading" popup.
    fn reader_key(&self, page: usize) -> Option<PageKey> {
        if self.screen() != Screen::Reader || self.overlay.is_some() || self.restyle || self.waiting.is_some() {
            return None;
        }
        let reader = self.reader.as_ref()?;
        Some(PageKey::new(reader, page, self.style, self.battery(), self.bar_shows_battery(), self.bar_clock(), self.pace))
    }

    /// Whether the status bar draws the battery, so a reading changes the
    /// page. Without the engine the bar shows only the page in the chapter.
    fn bar_shows_battery(&self) -> bool {
        statusbar::IMPLEMENTED && self.status_bar.shows_battery()
    }

    /// Draws the page a forward turn would show next on `target`, whole, if
    /// it's worth it: the reader page is on top with nothing over it, the
    /// last change is drawn, and the turn stays in the chapter (crossing
    /// one reads the card and lays out, so it isn't drawn ahead). Returns
    /// whether it drew. Draws nothing when `target` already holds that page
    /// from an earlier call, so call it whenever the UI is idle. Keep
    /// `target` as it is until `take_prerendered` or the next call.
    ///
    /// # Errors
    ///
    /// The target's draw error. The page isn't recorded as drawn then.
    pub fn prerender<D: DrawTarget<Color = Gray4>>(&mut self, target: &mut D) -> Result<bool, D::Error> {
        if self.dirty.is_some() {
            return Ok(false);
        }
        let Some((page, next)) = self.reader.as_ref().and_then(|r| Some((r.page_in_chapter().0, r.next_in_chapter()?))) else {
            self.prerendered = None;
            return Ok(false);
        };
        let Some(key) = self.reader_key(next) else {
            self.prerendered = None;
            return Ok(false);
        };
        if self.prerendered == Some(key) {
            return Ok(false);
        }
        // `target` is overwritten from here: a failed draw leaves no valid page.
        self.prerendered = None;
        let battery = self.battery();
        if let Some(reader) = &mut self.reader {
            reader.show_page_in_chapter(next);
        }
        let mut frame = Frame::draw(target).with_battery(battery);
        screens::build(Screen::Reader, &self.ctx(), &mut frame);
        let drawn = frame.finish();
        if let Some(reader) = &mut self.reader {
            reader.show_page_in_chapter(page);
        }
        drawn?;
        self.prerendered = Some(key);
        Ok(true)
    }

    /// Call before `render`. If the change waiting to be drawn is the page
    /// `prerender` drew last, marks it drawn and returns its refresh: the
    /// caller shows that buffer (swaps it in for the one `render` draws on)
    /// instead of calling `render`. Otherwise returns `None` and changes
    /// nothing. Once something waits to be drawn, the spare buffer is free
    /// afterwards whatever the answer; with nothing waiting it stays valid.
    pub fn take_prerendered(&mut self) -> Option<Refresh> {
        // Nothing to draw (a gauge reading, a deadline): the page stays valid.
        let refresh = self.dirty?;
        let prerendered = self.prerendered.take()?;
        let page = self.reader.as_ref()?.page_in_chapter().0;
        // A turn marks a screen change; a partial one (a battery reading
        // alone) draws less than a whole frame.
        if !matches!(refresh, Refresh::Screen | Refresh::Turn) || self.reader_key(page) != Some(prerendered) {
            return None;
        }
        self.dirty = None;
        self.overlay_only = false;
        self.page_kept = false;
        // What `render` records about the frame it drew.
        self.drawn = self.covered();
        self.darkness_row_drawn = self.render.antialias;
        // Equal keys: the spare frame shows this clock.
        self.clock_drawn = self.bar_clock();
        Some(refresh)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::{
        Key,
        input::Event,
        nav::{Action, GoMode, Stepped},
    };

    type Ui = super::super::Ui<crate::storage::MemStorage>;

    fn prerender(ui: &mut Ui, target: &mut Pixels) -> bool {
        let Ok(drew) = ui.prerender(target);
        drew
    }

    /// A forward turn takes the prerendered page; checks it's the frame
    /// `render` draws.
    fn assert_takes(ui: &mut Ui, spare: &Pixels) {
        assert_eq!(ui.take_prerendered(), Some(Refresh::Turn));
        assert_eq!(rendered(ui), None, "taken: nothing left to draw");
        assert!(full_frame(ui).0 == spare.0, "the prerendered page is the one render draws");
    }

    #[test]
    fn a_forward_turn_takes_the_prerendered_page() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        // Idle again with nothing new: the page is already there.
        assert!(!prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        assert_takes(&mut ui, &spare);
        // The next page's turn works the same way.
        assert!(prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::VolumeDown));
        assert_takes(&mut ui, &spare);
    }

    #[test]
    fn a_wake_with_nothing_to_draw_keeps_the_page_drawn_ahead() {
        // A gauge reading or a deadline wakes the loop: it asks, finds
        // nothing to draw, and the page drawn ahead must stay valid.
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), None);
        assert!(!prerender(&mut ui, &mut spare), "drawn again though nothing changed");
        ui.handle(Event::Key(Key::Next));
        assert_takes(&mut ui, &spare);
    }

    #[test]
    fn a_backward_turn_redraws() {
        let mut ui = reading();
        ui.handle(Event::Key(Key::Next));
        rendered(&mut ui);
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
        assert_eq!(ui.reader().map(|r| r.page_in_chapter().0), Some(0));
    }

    #[test]
    fn two_turns_before_a_draw_redraw() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
    }

    #[test]
    fn a_settings_change_redraws() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        // Menu, typography, a size step, back to the page, then a turn.
        tap(&mut ui, 342, 600);
        ui.act(Action::Open(Screen::Typography { page: 0 }));
        ui.act(Action::Open(Screen::Step(Stepped::Size)));
        ui.act(Action::Step(Stepped::Size, 1));
        rendered(&mut ui);
        ui.act(Action::Back);
        ui.act(Action::Back);
        ui.act(Action::Menu(false));
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
    }

    #[test]
    fn a_text_setting_toggle_redraws_even_without_leaving_the_page_in_between() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        // Straight from a queued tap to a turn, with no render between: the
        // turn is dropped, since the book must be laid out again first.
        ui.act(Action::SetJustify(!ui.settings.justify));
        assert_eq!(ui.screen(), Screen::Reader);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(ui.reader().map(|r| r.page_in_chapter().0), Some(0));
    }

    #[test]
    fn a_font_render_change_redraws() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.act(Action::SetAntiAlias(!ui.render.antialias));
        assert_eq!(ui.screen(), Screen::Reader);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.reader().map(|r| r.page_in_chapter().0), Some(1));
        assert_eq!(ui.take_prerendered(), None);
    }

    #[test]
    fn a_ruled_lines_change_redraws() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.act(Action::SetRuled(crate::ruled::Settings { on: true, ..ui.ruled }));
        assert_eq!(ui.screen(), Screen::Reader);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        rendered(&mut ui);
        // With the rules on, the page drawn ahead holds them.
        assert!(prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        assert_takes(&mut ui, &spare);
    }

    #[test]
    fn a_jump_redraws() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        ui.act(Action::GoStep(3));
        ui.act(Action::GoConfirm);
        assert_eq!(ui.screen(), Screen::Reader);
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        // From the new place, the next page is drawn ahead again.
        assert!(prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        assert_takes(&mut ui, &spare);
    }

    #[test]
    fn the_menu_and_overlays_keep_the_prerendered_page() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        // The menu opens and closes over the page.
        tap(&mut ui, 342, 600);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        rendered(&mut ui);
        ui.act(Action::Menu(false));
        rendered(&mut ui);
        // The frontlight pull-down, a step, and closed.
        ui.act(Action::PullDown);
        rendered(&mut ui);
        ui.act(Action::LightStep { warmth: false, delta: 1 });
        rendered(&mut ui);
        ui.act(Action::CloseOverlay);
        rendered(&mut ui);
        assert!(!prerender(&mut ui, &mut spare), "still valid: nothing to draw again");
        ui.handle(Event::Key(Key::Next));
        assert_takes(&mut ui, &spare);
    }

    #[test]
    fn a_page_key_over_the_menu_takes_the_prerendered_page() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        tap(&mut ui, 342, 600);
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Reader);
        assert_takes(&mut ui, &spare);
    }

    #[test]
    fn nothing_is_drawn_ahead_under_an_overlay_or_a_menu_or_off_the_reader() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        tap(&mut ui, 342, 600);
        rendered(&mut ui);
        assert!(!prerender(&mut ui, &mut spare));
        ui.act(Action::Menu(false));
        // A change not yet drawn: it goes first.
        assert!(!prerender(&mut ui, &mut spare));
        rendered(&mut ui);
        ui.act(Action::PullDown);
        rendered(&mut ui);
        assert!(!prerender(&mut ui, &mut spare));
        let mut ui = new();
        rendered(&mut ui);
        assert!(!prerender(&mut ui, &mut spare));
    }

    #[test]
    fn the_chapters_last_page_is_not_drawn_ahead() {
        let mut ui = reading();
        let pages = ui.reader().map_or(0, |r| r.page_in_chapter().1);
        assert!(pages > 1, "the test book's chapters run over a page");
        for _ in 1..pages {
            ui.handle(Event::Key(Key::Next));
            rendered(&mut ui);
        }
        assert_eq!(ui.reader().map(|r| r.page_in_chapter().0), Some(pages - 1));
        let mut spare = Pixels::new();
        assert!(!prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.reader().map(|r| (r.position().chapter, r.page_in_chapter().0)), Some((1, 0)));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
    }

    #[test]
    fn a_page_drawn_ahead_then_dropped_by_the_last_page_is_not_taken_later() {
        let mut ui = reading();
        let pages = ui.reader().map_or(0, |r| r.page_in_chapter().1);
        let mut spare = Pixels::new();
        for _ in 1..pages {
            assert!(prerender(&mut ui, &mut spare));
            ui.handle(Event::Key(Key::Next));
            assert_takes(&mut ui, &spare);
        }
        // On the last page nothing is drawn ahead, and the next chapter's
        // first page is drawn whole.
        assert!(!prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
    }

    #[test]
    fn a_battery_reading_redraws_only_when_the_bar_shows_it() {
        let mut ui = reading();
        ui.set_battery(Some(Battery { percent: 80, charging: false }));
        rendered(&mut ui);
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.set_battery(Some(Battery { percent: 79, charging: false }));
        ui.handle(Event::Key(Key::Next));
        if ui.bar_shows_battery() {
            assert_eq!(ui.take_prerendered(), None);
            assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
        } else {
            assert_takes(&mut ui, &spare);
        }
    }

    #[test]
    fn a_battery_change_counts_when_the_bar_shows_it() {
        let reader = reading();
        let reader = reader.reader().expect("open");
        let (full, low) = (Some(Battery { percent: 80, charging: false }), Some(Battery { percent: 79, charging: false }));
        assert_ne!(PageKey::new(reader, 1, 0, full, true, None, None), PageKey::new(reader, 1, 0, low, true, None, None));
        assert_ne!(PageKey::new(reader, 1, 0, full, true, None, None), PageKey::new(reader, 1, 0, None, true, None, None));
        assert_eq!(PageKey::new(reader, 1, 0, full, false, None, None), PageKey::new(reader, 1, 0, low, false, None, None));
        // So does the pace the time left comes from.
        let pace = Pace::new(30, 20);
        assert_ne!(PageKey::new(reader, 1, 0, full, false, None, pace), PageKey::new(reader, 1, 0, full, false, None, None));
        // The page and the style always count.
        assert_ne!(PageKey::new(reader, 1, 0, full, false, None, None), PageKey::new(reader, 2, 0, full, false, None, None));
        assert_ne!(PageKey::new(reader, 1, 0, full, false, None, None), PageKey::new(reader, 1, 1, full, false, None, None));
    }

    #[test]
    fn another_book_has_another_key() {
        let mut ui = reading_with(&[("/c.txt", b"Chapter 1\n\nOther words.")]);
        let b = ui.reader().map(|r| PageKey::new(r, 1, 0, None, false, None, None));
        ui.open_book("/c.txt");
        let c = ui.reader().map(|r| PageKey::new(r, 1, 0, None, false, None, None));
        assert!(b.is_some() && c.is_some());
        assert_ne!(b, c);
    }

    #[test]
    fn taking_the_page_leaves_the_kept_page_logic_right() {
        // After a taken page, the menu opens over it and closes again
        // drawing only what the menu covered: the frame must match a full draw.
        let mut ui = reading();
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), Some(Refresh::Turn));
        tap(&mut ui, 342, 600);
        let Ok(_) = ui.render(&mut spare);
        ui.act(Action::Menu(false));
        let Ok(_) = ui.render(&mut spare);
        assert!(full_frame(&ui).0 == spare.0);
    }

    #[test]
    fn rules_turned_on_from_the_menu_show_when_it_closes() {
        // The menu keeps the page under it from the last frame: a change on
        // the Ruled Lines screen must draw it again.
        let mut ui = reading();
        let mut panel = Pixels::new();
        tap(&mut ui, 342, 600);
        let Ok(_) = ui.render(&mut panel);
        let plain = full_frame(&ui);
        ui.act(Action::Open(Screen::RuledLines));
        let Ok(_) = ui.render(&mut panel);
        ui.act(Action::SetRuled(crate::ruled::Settings { on: true, ..ui.ruled }));
        for action in [Action::Back, Action::Menu(false)] {
            let Ok(_) = ui.render(&mut panel);
            ui.act(action);
            let Ok(_) = ui.render(&mut panel);
            assert!(full_frame(&ui).0 == panel.0, "after {action:?}");
        }
        assert_eq!(ui.screen(), Screen::Reader);
        assert!(plain.0 != panel.0, "the rules show");
    }

    #[test]
    fn fnv1a_matches_the_reference_values() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
