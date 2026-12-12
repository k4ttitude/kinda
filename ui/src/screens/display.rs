//! Display settings (`13-settings-display.html`): how often a full refresh
//! comes, and the way to the frontlight pull-down.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{foot_note, open, strip};
use crate::{
    device::{Display, PageTurn, REFRESH_EVERY},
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

pub fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, display: Display, light: Light) {
    strip(frame, false);
    frame.header(s::DISPLAY, true);
    let refresh = every(display.refresh_every);
    let mut level = Buf::<8>::new();
    if light.on {
        level.write_cut(format_args!("{}%", light.brightness));
    } else {
        level.write_cut(format_args!("{}", s::OFF));
    }
    frame.rows(&[
        Row::link(s::FULL_REFRESH, open(Screen::RefreshEvery)).value(refresh.as_str()),
        Row::link(s::FRONTLIGHT, Action::PullDown).value(level.as_str()),
        // A tap steps to the next style.
        Row::link(s::PAGE_TURN, Action::SetPageTurn(display.page_turn.next())).value(page_turn_label(display.page_turn)),
    ]);
    foot_note(frame, s::REFRESH_NOTE);
}

fn page_turn_label(style: PageTurn) -> &'static str {
    let [fade, aligned, clear, sweep] = s::PAGE_TURNS;
    match style {
        PageTurn::Fade => fade,
        PageTurn::Aligned => aligned,
        PageTurn::Clear => clear,
        PageTurn::Sweep => sweep,
    }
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
