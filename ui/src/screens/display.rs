//! Display settings (`13-settings-display.html`): how often a full refresh
//! comes, and the ways to the frontlight pull-down and the clock.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{datetime::time_text, foot_note, open, strip};
use crate::{
    clock::DateTime,
    device::{Display, REFRESH_EVERY, TurnTable},
    gfx::text::Buf,
    light::Light,
    nav::{Action, Screen},
    strings as s,
    view::{Frame, Row},
};

/// "Every page", or "Every 6 pages".
fn every(n: u8) -> Buf<24> {
    let mut out = Buf::<24>::new();
    if n == 1 {
        out.write_cut(format_args!("{}", s::EVERY_PAGE));
    } else {
        out.write_cut(format_args!("{} {n} {}", s::EVERY, s::PAGES));
    }
    out
}

pub fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, display: Display, light: Light, now: Option<DateTime>) {
    strip(frame, false);
    frame.header(s::DISPLAY, true);
    let refresh = every(display.refresh_every);
    let mut level = Buf::<8>::new();
    if light.on {
        level.write_cut(format_args!("{}%", light.brightness));
    } else {
        level.write_cut(format_args!("{}", s::OFF));
    }
    let table = match display.turn_table {
        TurnTable::Aligned => s::TURN_ALIGNED,
        TurnTable::StrongBlack => s::TURN_STRONG_BLACK,
        TurnTable::RedriveBlack => s::TURN_REDRIVE_BLACK,
    };
    let time = now.map(time_text);
    frame.rows(&[
        Row::link(s::FULL_REFRESH, open(Screen::RefreshEvery)).value(refresh.as_str()),
        Row::link(s::FRONTLIGHT, Action::PullDown).value(level.as_str()),
        Row::link(s::DATE_AND_TIME, open(Screen::DateTime)).value(time.as_ref().map_or(s::NOT_SET, Buf::as_str)),
        // Test only: a tap goes to the next page turn table.
        Row::act(s::TURN_TABLE, Action::SetTurnTable(display.turn_table.next())).value(table),
    ]);
    foot_note(frame, s::REFRESH_NOTE);
}

/// The choices of "Full refresh", one checked.
pub fn refresh_every<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, display: Display) {
    strip(frame, false);
    frame.header(s::FULL_REFRESH, true);
    let labels = REFRESH_EVERY.map(every);
    let rows: [Row<'_>; REFRESH_EVERY.len()] = core::array::from_fn(|i| {
        let n = REFRESH_EVERY[i];
        Row::choice(labels[i].as_str(), Action::SetRefreshEvery(n), n == display.refresh_every)
    });
    frame.rows(&rows);
}
