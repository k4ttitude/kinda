//! The "Date and time" screen's side of the clock. The UI can't reach the
//! RTC: "Set", or the time from "Update over Wi-Fi", leaves a request, the firmware (or the sim) takes it before
//! the next draw, writes the time and says whether that worked. Only then
//! does the UI take the time over.

use alloc::string::String;

use super::{Refresh, Screen, Ui};
use crate::{
    clock::{DateTime, Field},
    stats::Timestamp,
    storage::Storage,
    strings as s,
};

/// The new time on its way to the RTC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Request {
    #[default]
    None,
    /// "Set" was tapped: `take_clock_request` hands it out.
    Wanted(Timestamp),
    /// Handed out, waiting for `clock_written`.
    Taken(Timestamp),
}

/// How far an RTC reading may be from the UI's own time before the UI takes
/// it over. Both cut to whole seconds, so they differ by up to one with no
/// drift at all; taking that would now and then turn the minute back. A real
/// correction still may: at an hour between readings that's rare.
const SYNC_SLACK_S: u64 = 1;

impl<S: Storage> Ui<S> {
    /// The time the user just set or had updated, once. Write it to the RTC, then call
    /// `clock_written`, before the next `render`.
    #[must_use]
    pub fn take_clock_request(&mut self) -> Option<Timestamp> {
        let Request::Wanted(at) = self.clock_request else { return None };
        self.clock_request = Request::Taken(at);
        Some(at)
    }

    /// Whether the RTC now holds the time `take_clock_request` gave. Call it
    /// after `tick`. If it doesn't, the time stays as it was and a message
    /// says so.
    pub fn clock_written(&mut self, written: bool) {
        let Request::Taken(at) = core::mem::take(&mut self.clock_request) else { return };
        let from_network = self.network_time_written(written);
        if written {
            self.set_time(Some(at));
        }
        if from_network && !written {
            return;
        }
        if written {
            if !from_network {
                self.forget_zone();
            }
            if self.screen() == Screen::DateTime {
                self.act(super::Action::Back);
            }
        } else {
            self.notice = String::from(s::CLOCK_FAILED);
            self.notice_title = s::CANT_SET_CLOCK;
            self.open(Screen::Notice);
        }
    }

    /// A later reading of the RTC, to correct the drift of the `tick`
    /// clock. Call it after `tick`. A reading within a second of the UI's
    /// own time changes nothing.
    pub fn sync_time(&mut self, rtc: Timestamp) {
        if self.now().is_none_or(|now| now.0.abs_diff(rtc.0) > SYNC_SLACK_S) {
            self.set_time(Some(rtc));
        }
    }

    /// Starts the screen from the time now, or from a fixed recent date
    /// while the clock is unset.
    pub(super) fn start_clock_draft(&mut self) {
        self.clock_draft = self.now().and_then(DateTime::from_timestamp).unwrap_or(DateTime::START);
    }

    /// A tap on - or +. Nothing while a time is on its way to the RTC: that
    /// one was already chosen.
    pub(super) fn step_clock(&mut self, field: Field, delta: i8) {
        if self.clock_request == Request::None {
            self.clock_draft = self.clock_draft.step(field, delta);
            self.mark(Refresh::Partial);
        }
    }

    /// "Set": asks for the time on screen, from its first second.
    pub(super) fn request_clock(&mut self) {
        if self.clock_request == Request::None {
            self.clock_request = Request::Wanted(self.clock_draft.at_the_minute().timestamp());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::*, *};
    use crate::{input::Event, nav::Action, view::Frame};

    type Ui = super::super::Ui<crate::storage::MemStorage>;

    /// 2026-12-22, a Tuesday, at 14:05:30.
    const TUESDAY_1405: Timestamp = Timestamp(851_263_530);
    /// The top of the first row, under the strip, the header and the date.
    const ROWS_Y: i32 = 2 + 48 + 96 + 32 + 24 + BOLD_38;
    const BOLD_38: i32 = crate::gfx::text::BOLD_38.line_height();
    /// The middles of the -10, -, + and +10 columns.
    const COLUMNS_X: [i32; 4] = [214, 310, 506, 602];

    fn step(ui: &mut Ui, row: i32, column: usize) {
        tap(ui, COLUMNS_X[column], ROWS_Y + row * 96 + 48);
    }

    fn tap_set(ui: &mut Ui) {
        tap(ui, 342, ROWS_Y + 5 * 96 + 32 + 48);
    }

    /// Settings, Display, then Date and time, by touch.
    fn opened(now: Option<Timestamp>) -> Ui {
        let mut ui = new();
        ui.set_time(now);
        ui.act(Action::Open(Screen::Display));
        tap(&mut ui, 300, 146 + 2 * 96 + 48);
        assert_eq!(ui.screen(), Screen::DateTime);
        rendered(&mut ui);
        ui
    }

    fn stamp(year: u16, month: u8, day: u8, hour: u8, minute: u8) -> Timestamp {
        DateTime::new(year, month, day, hour, minute, 0).expect("real").timestamp()
    }

    #[test]
    fn set_asks_for_the_stepped_time_and_shows_it_once_written() {
        let mut ui = opened(Some(TUESDAY_1405));
        for (row, column) in [(0, 2), (1, 1), (2, 3), (3, 2), (4, 0), (4, 1)] {
            step(&mut ui, row, column);
            assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        }
        assert_eq!((ui.take_clock_request(), ui.now()), (None, Some(TUESDAY_1405)), "steps alone set nothing");
        tap_set(&mut ui);
        assert_eq!(ui.now(), Some(TUESDAY_1405), "not before the RTC has it");
        // 22 plus 10 wraps in November's 30 days.
        let wanted = stamp(2027, 11, 2, 15, 54);
        assert_eq!(ui.take_clock_request(), Some(wanted));
        assert_eq!(ui.take_clock_request(), None, "handed out once");
        ui.clock_written(true);
        assert_eq!((ui.now(), ui.screen()), (Some(wanted), Screen::Display));
        assert_eq!(ui.take_clock_request(), None);
    }

    #[test]
    fn a_failed_write_keeps_the_time_and_says_so() {
        for before in [Some(TUESDAY_1405), None] {
            let mut ui = opened(before);
            step(&mut ui, 0, 2);
            tap_set(&mut ui);
            assert!(ui.take_clock_request().is_some());
            ui.clock_written(false);
            assert_eq!((ui.now(), ui.screen()), (before, Screen::Notice));
            assert_eq!(ui.notice_title, s::CANT_SET_CLOCK);
            // Back to the same steps, to try again.
            ui.act(Action::Back);
            assert_eq!((ui.screen(), ui.clock_draft.get(Field::Year)), (Screen::DateTime, 2027));
            tap_set(&mut ui);
            assert!(ui.take_clock_request().is_some());
        }
    }

    #[test]
    fn an_unset_clock_starts_from_a_recent_date() {
        let mut ui = opened(None);
        assert_eq!(ui.clock_draft, DateTime::START);
        tap_set(&mut ui);
        assert_eq!(ui.take_clock_request(), Some(stamp(2026, 12, 22, 12, 0)));
    }

    #[test]
    fn leaving_without_set_changes_nothing_and_the_next_visit_starts_over() {
        let mut ui = opened(Some(TUESDAY_1405));
        step(&mut ui, 0, 2);
        ui.act(Action::Back);
        assert_eq!((ui.take_clock_request(), ui.now()), (None, Some(TUESDAY_1405)));
        ui.act(Action::Open(Screen::DateTime));
        assert_eq!(ui.clock_draft.get(Field::Year), 2026);
    }

    #[test]
    fn taps_after_set_dont_change_the_time_on_its_way() {
        let mut ui = opened(Some(TUESDAY_1405));
        tap_set(&mut ui);
        step(&mut ui, 0, 2);
        tap_set(&mut ui);
        assert_eq!(ui.take_clock_request(), Some(stamp(2026, 12, 22, 14, 5)));
        tap_set(&mut ui);
        assert_eq!(ui.take_clock_request(), None);
        // Left before the answer: the time still goes in, the screen stays.
        ui.handle(Event::Key(crate::Key::Home));
        ui.clock_written(true);
        assert_eq!((ui.now(), ui.screen()), (Some(stamp(2026, 12, 22, 14, 5)), Screen::Home));
    }

    #[test]
    fn an_answer_nobody_asked_for_is_ignored() {
        let mut ui = opened(Some(TUESDAY_1405));
        ui.clock_written(true);
        ui.clock_written(false);
        assert_eq!((ui.now(), ui.screen()), (Some(TUESDAY_1405), Screen::DateTime));
    }

    #[test]
    fn a_sync_corrects_drift_but_not_a_rounded_second() {
        let mut ui = reading();
        ui.status_bar = "top: right=clock".parse().expect("parses");
        ui.sync_time(TUESDAY_1405);
        assert_eq!(ui.now(), Some(TUESDAY_1405), "an unset clock takes any reading");
        ui.tick(30_000);
        rendered(&mut ui);
        // 14:06:00 here, 14:05:59 there: the minute doesn't turn back.
        ui.sync_time(Timestamp(TUESDAY_1405.0 + 29));
        assert_eq!((ui.now(), rendered(&mut ui)), (Some(Timestamp(TUESDAY_1405.0 + 30)), None));
        ui.sync_time(Timestamp(TUESDAY_1405.0 + 32));
        assert_eq!(ui.now(), Some(Timestamp(TUESDAY_1405.0 + 32)));
        // Two minutes behind: taken over, and the bar shows it.
        ui.sync_time(Timestamp(TUESDAY_1405.0 - 120));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(ui.now(), Some(Timestamp(TUESDAY_1405.0 - 120)));
    }

    #[test]
    fn the_strip_shows_the_time_only_while_its_set() {
        let strip = |now| {
            let mut ui = new();
            ui.set_time(now);
            ui.act(Action::Open(Screen::Display));
            let mut pixels = Pixels::new();
            let Ok(_) = ui.render(&mut pixels);
            // The left half of the strip's 48 rows holds only the time.
            let width = crate::SCREEN_SIZE.width as usize;
            let left: alloc::vec::Vec<_> = pixels.0.chunks(width).take(48).flat_map(|row| row.iter().take(width / 2).copied()).collect();
            left
        };
        let blank = strip(None);
        assert!(blank.iter().all(|c| *c == blank[0]), "nothing while unset");
        let two = strip(Some(TUESDAY_1405));
        assert!(two != blank);
        assert!(two == strip(Some(Timestamp(TUESDAY_1405.0 + 29))), "the same minute");
        assert!(two != strip(Some(Timestamp(TUESDAY_1405.0 + 30))));
    }

    #[test]
    fn a_new_minute_doesnt_redraw_the_strip() {
        let mut ui = new();
        ui.set_time(Some(TUESDAY_1405));
        ui.act(Action::Open(Screen::Display));
        rendered(&mut ui);
        ui.tick(60_000);
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn every_button_is_big_enough() {
        // Down the - column and across a row: 96 px of taps each.
        let hit = |x, y| {
            let mut frame = Frame::hit_test(embedded_graphics::prelude::Point::new(x, y));
            crate::screens::build(Screen::DateTime, &opened(None).ctx(), &mut frame);
            frame.hit()
        };
        let minute = |delta| Some(Action::StepClock(Field::Minute, delta));
        let y = ROWS_Y + 4 * 96;
        for (x, delta) in COLUMNS_X.into_iter().zip([-10, -1, 1, 10]) {
            for (dx, dy) in [(-47, 1), (47, 94)] {
                assert_eq!(hit(x + dx, y + dy), minute(delta), "{x} {dx} {dy}");
            }
        }
        // A part without tens leaves those columns empty.
        assert_eq!(hit(COLUMNS_X[0], ROWS_Y + 48), None);
    }
}
