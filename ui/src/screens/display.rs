//! Display settings (`13-settings-display.html`): how often a full refresh
//! comes, and the way to the frontlight pull-down.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{foot_note, open, strip};
use crate::{
    device::{ALIGNED_CUT_FROM, AlignedScope, Display, PageTurn, REFRESH_EVERY},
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
    ]);
    let on = match display.page_turn {
        PageTurn::Fade => 0,
        PageTurn::Aligned => 1,
        PageTurn::Sweep => 2,
    };
    let aligned = display.page_turn == PageTurn::Aligned;
    frame.choice(s::PAGE_TURN, &s::PAGE_TURNS, on, &[PageTurn::Fade, PageTurn::Aligned, PageTurn::Sweep].map(Action::SetPageTurn), aligned);
    if aligned {
        aligned_tuning(frame, display);
    }
    foot_note(frame, s::REFRESH_NOTE);
}

/// Temporary tuning rows for Aligned (remove once values are picked): the
/// phase it cuts erases before, which steps through `ALIGNED_CUT_FROM` on
/// a tap, and which transitions it cuts.
fn aligned_tuning<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, display: Display) {
    let mut from = Buf::<8>::new();
    from.write_cut(format_args!("{}", display.aligned_cut_from));
    let at = ALIGNED_CUT_FROM.iter().position(|&n| n == display.aligned_cut_from).unwrap_or(0);
    let next = ALIGNED_CUT_FROM.get(at + 1).or(ALIGNED_CUT_FROM.first()).copied().unwrap_or(display.aligned_cut_from);
    // A link row for its look, but a tap steps the value in place; it opens
    // no screen.
    frame.row(&Row::link(s::ALIGNED_CUT_FROM, Action::SetAlignedCutFrom(next)).value(from.as_str()), true);
    let on = match display.aligned_scope {
        AlignedScope::Edges => 0,
        AlignedScope::All => 1,
    };
    frame.choice(s::ALIGNED_CUTS, &s::ALIGNED_SCOPES, on, &[AlignedScope::Edges, AlignedScope::All].map(Action::SetAlignedScope), false);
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
