//! The wall clock, and the status bar's clock and date. The firmware or the
//! sim sets the RTC time with `set_time`; between calls `Ui` moves it on by
//! the `tick` clock, so the bar's minute changes even with no input.
//!
//! When the reader page is up and a bar shows the clock (or only the date),
//! `deadline` wakes the loop as the minute (or the day) turns, and `tick`
//! marks a partial redraw. The panel then drives only the pixels that
//! changed: the bar's few digits, as a battery reading does. The reader
//! menu and go to hide both bars under their own, so they don't wake for
//! it; closing them redraws the bar rows with the time then.

use super::{Screen, Ui};
use crate::{stats::Timestamp, statusbar, storage::Storage};

/// Ms per second, for moving the RTC time on by the `tick` clock.
const SECOND_MS: u64 = 1000;

impl<S: Storage> Ui<S> {
    /// The time of day from the RTC, `None` while it isn't set. Reading
    /// Stats stamps events with it, and the status bar shows it. Call it
    /// after `tick`: the time counts on from that tick.
    pub fn set_time(&mut self, now: Option<Timestamp>) {
        let was_set = self.now.is_some();
        self.now = now;
        self.now_set_ms = self.clock_ms;
        // Stats and home's heatmap look different without a clock, and on
        // the stats screen a tap hits other things: they must be drawn again
        // before the next input.
        if was_set != now.is_some() && matches!(self.screen(), Screen::Home | Screen::Stats { .. }) {
            self.mark(super::Refresh::Screen);
        }
        self.mark_if_bar_clock_changed();
    }

    /// The RTC time now: the last `set_time`, moved on by the `tick`
    /// clock since. Seconds are cut, so it lags the RTC by under a second.
    pub(super) fn now(&self) -> Option<Timestamp> {
        let elapsed_s = self.clock_ms.saturating_sub(self.now_set_ms) / SECOND_MS;
        self.now.map(|set| Timestamp(set.0.saturating_add(elapsed_s)))
    }

    /// How long one value of the status bar's clock lasts, in seconds: a
    /// minute when a bar shows the clock, a day when one shows only the
    /// date. `None` when no shown bar holds either, or the reader page
    /// isn't on top: then the time changes nothing on screen.
    fn bar_clock_period_s(&self) -> Option<u64> {
        if !statusbar::IMPLEMENTED || self.screen() != Screen::Reader || self.reader.is_none() {
            return None;
        }
        let config = &self.status_bar;
        if config.shows_clock() {
            Some(Timestamp::MINUTE)
        } else if config.shows_date() {
            Some(Timestamp::DAY)
        } else {
            None
        }
    }

    /// What of the time the status bar shows now, as a count of its
    /// periods (minutes or days since 2000): equal values draw the same
    /// clock. `None` when the bar shows no clock or date, or the clock
    /// isn't set (the bar then shows `--:--`, which doesn't change).
    pub(super) fn bar_clock(&self) -> Option<u64> {
        let period = self.bar_clock_period_s()?;
        Some(self.now()?.0 / period)
    }

    /// When, on the `tick` clock, the status bar's clock next changes.
    pub(super) fn bar_clock_deadline(&self) -> Option<u64> {
        let period = self.bar_clock_period_s()?;
        let set = self.now?;
        let now = self.now()?.0;
        let next = (now / period).saturating_add(1).saturating_mul(period);
        let after_set_s = next.saturating_sub(set.0);
        Some(self.now_set_ms.saturating_add(after_set_s.saturating_mul(SECOND_MS)))
    }

    /// Marks a partial redraw if the status bar's clock differs from the
    /// one last drawn. A screen change marks its own redraw; this catches
    /// the minute turning on a page that stays.
    pub(super) fn mark_if_bar_clock_changed(&mut self) {
        if self.bar_clock() != self.clock_drawn {
            self.mark_same_style(super::Refresh::Partial);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::{
        Key,
        input::Event,
        nav::{Action, Refresh},
        screens::reader_state,
        view::NullTarget,
    };

    type Ui = super::super::Ui<crate::storage::MemStorage>;

    /// 2026-12-22, a Tuesday, at 14:05:30.
    const TUESDAY_1405: Timestamp = Timestamp(851_263_530);

    fn prerender(ui: &mut Ui, target: &mut Pixels) -> bool {
        let Ok(drew) = ui.prerender(target);
        drew
    }

    fn with_bar(ui: &mut Ui, config: &str) {
        ui.status_bar = config.parse().expect("the test's config parses");
    }

    #[test]
    fn the_bar_gets_the_rtc_time_and_date() {
        use crate::statusbar::{Date, Time, Weekday};
        let ui = reading();
        let reader = ui.reader().expect("open");
        let state = reader_state(reader, None, Some(TUESDAY_1405), None);
        assert_eq!(state.time, Some(Time { hour: 14, minute: 5 }));
        assert_eq!(state.date, Some(Date { month: 12, day: 22, weekday: Weekday::Tuesday }));
        // 2028-02-29, a Tuesday too, at 23:59.
        let leap = Timestamp(10_286 * Timestamp::DAY + 23 * Timestamp::HOUR + 59 * Timestamp::MINUTE);
        let state = reader_state(reader, None, Some(leap), None);
        assert_eq!(state.time, Some(Time { hour: 23, minute: 59 }));
        assert_eq!(state.date, Some(Date { month: 2, day: 29, weekday: Weekday::Tuesday }));
        // 2000-01-01 at midnight, a Saturday: day 0.
        let state = reader_state(reader, None, Some(Timestamp(0)), None);
        assert_eq!(state.time, Some(Time { hour: 0, minute: 0 }));
        assert_eq!(state.date, Some(Date { month: 1, day: 1, weekday: Weekday::Saturday }));
    }

    #[test]
    fn an_unset_clock_leaves_the_bar_clock_unset() {
        let ui = reading();
        let state = reader_state(ui.reader().expect("open"), None, None, None);
        assert_eq!((state.time, state.date), (None, None));
    }

    #[test]
    fn the_time_counts_on_from_set_time() {
        let mut ui = reading();
        ui.tick(5_000);
        ui.set_time(Some(TUESDAY_1405));
        ui.tick(5_999);
        assert_eq!(ui.now(), Some(TUESDAY_1405));
        ui.tick(65_000);
        assert_eq!(ui.now(), Some(Timestamp(TUESDAY_1405.0 + 60)));
        ui.set_time(None);
        assert_eq!(ui.now(), None);
    }

    #[test]
    fn the_minute_turning_redraws_a_page_whose_bar_shows_the_clock() {
        let mut ui = reading();
        with_bar(&mut ui, "top: right=clock");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        // 14:05:30: the minute turns in 30 s.
        assert_eq!(ui.deadline(), Some(30_000));
        ui.tick(29_999);
        assert_eq!(rendered(&mut ui), None);
        ui.tick(30_000);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(ui.deadline(), Some(90_000));
    }

    #[test]
    fn a_bar_without_the_clock_never_redraws_for_it() {
        let mut ui = reading();
        with_bar(&mut ui, "top: left=book_title right=battery");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        assert_eq!(ui.bar_clock_deadline(), None);
        ui.tick(30_000);
        assert_eq!(rendered(&mut ui), None);
        // A hidden bar's clock doesn't count either.
        with_bar(&mut ui, "top: shown=off right=clock");
        assert_eq!(ui.bar_clock_deadline(), None);
    }

    #[test]
    fn a_date_alone_redraws_at_midnight() {
        let mut ui = reading();
        with_bar(&mut ui, "bottom: center=date");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        let to_midnight_s = Timestamp::DAY - TUESDAY_1405.0 % Timestamp::DAY;
        assert_eq!(ui.bar_clock_deadline(), Some(to_midnight_s * 1000));
        ui.tick(60_000);
        assert_eq!(rendered(&mut ui), None, "a new minute doesn't change the date");
    }

    #[test]
    fn an_unset_clock_never_wakes() {
        let mut ui = reading();
        with_bar(&mut ui, "top: right=clock");
        ui.set_time(None);
        rendered(&mut ui);
        assert_eq!(ui.bar_clock_deadline(), None);
    }

    #[test]
    fn off_the_reader_the_clock_doesnt_redraw() {
        let mut ui = new();
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        assert_eq!(ui.bar_clock_deadline(), None);
        ui.tick(30_000);
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn under_the_menu_the_clock_waits_and_closing_it_draws_the_new_minute() {
        let mut ui = reading();
        with_bar(&mut ui, "top: right=clock");
        ui.set_time(Some(TUESDAY_1405));
        // One frame drawn on throughout, as the panel's buffer.
        let mut screen = Pixels::new();
        let mut draw = |ui: &mut Ui| {
            let Ok(refresh) = ui.render(&mut screen);
            refresh
        };
        draw(&mut ui);
        tap(&mut ui, 342, 600);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        draw(&mut ui);
        // The menu's bars hide the status bar: no wake, nothing to draw.
        assert_eq!(ui.bar_clock_deadline(), None);
        ui.tick(30_000);
        assert_eq!(draw(&mut ui), None);
        // Closed: the frame shows 14:06, as a full draw would.
        ui.act(Action::Menu(false));
        draw(&mut ui);
        assert!(full_frame(&ui).0 == screen.0, "the bar shows the time now");
        assert_eq!(ui.bar_clock_deadline(), Some(90_000));
        ui.tick(31_000);
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn leaving_the_reader_stops_the_clock_redraws() {
        let mut ui = reading();
        with_bar(&mut ui, "top: right=clock");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Home));
        assert_ne!(ui.screen(), Screen::Reader);
        rendered(&mut ui);
        assert_eq!(ui.bar_clock_deadline(), None);
        ui.tick(30_000);
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn a_page_drawn_ahead_is_dropped_when_the_minute_turns_under_a_clock() {
        let mut ui = reading();
        with_bar(&mut ui, "top: right=clock");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        // The turn comes a minute later, set by the input's own stamp.
        ui.tick(30_000);
        ui.set_time(Some(Timestamp(TUESDAY_1405.0 + 30)));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
        let Ok(refresh) = ui.render(&mut NullTarget);
        assert_eq!(refresh, Some(Refresh::Turn));
    }

    #[test]
    fn a_page_drawn_ahead_stays_across_minutes_without_a_clock() {
        let mut ui = reading();
        with_bar(&mut ui, "top: left=book_title");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.tick(30_000);
        ui.set_time(Some(Timestamp(TUESDAY_1405.0 + 30)));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), Some(Refresh::Turn));
        assert!(full_frame(&ui).0 == spare.0, "the prerendered page is the one render draws");
    }

    #[test]
    fn a_page_drawn_ahead_in_the_same_minute_is_taken_under_a_clock() {
        let mut ui = reading();
        with_bar(&mut ui, "top: right=clock");
        ui.set_time(Some(TUESDAY_1405));
        rendered(&mut ui);
        let mut spare = Pixels::new();
        assert!(prerender(&mut ui, &mut spare));
        ui.tick(10_000);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), Some(Refresh::Turn));
        assert!(full_frame(&ui).0 == spare.0, "the prerendered page is the one render draws");
    }
}
