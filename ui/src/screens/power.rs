//! The lock screen (`01-lock-*.html`) and the Power settings
//! (`13-settings-power.html`).
//!
//! The lock screen is drawn once before power-off and stays on the panel,
//! so it uses grays and the whole panel, past the 2 px safe inset.

use alloc::{rc::Rc, string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{open, strip};
use crate::{
    SCREEN_SIZE,
    cover::{Fit, Image},
    device::{LockSource, Power, SLEEP_AFTER_MIN},
    gfx::{self, INK, PAPER, TINT, text::{self, Align, Buf}},
    nav::{Action, Screen},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, RADIUS, Row},
};

/// What the lock screen shows, worked out when Kinda goes to sleep.
#[derive(Clone, Debug, PartialEq)]
pub enum Lock {
    /// The last book's cover, with where the reader is.
    Book { cover: Rc<Image>, percent: u8, chapter: String, page: Option<(u32, u32)> },
    /// A picture from `/.kinda/sleep/`.
    Picture(Rc<Image>),
    /// The built-in art.
    Art,
}

/// Behind a cover or picture that doesn't fill the panel.
const BACKDROP: Gray4 = Gray4::new(2);
/// The info panel over the cover (`.lkinfo`).
const INFO_SIDE: i32 = 56;
const INFO_BOTTOM: i32 = 64;
const INFO_PAD_X: i32 = 28;
const INFO_PAD_Y: i32 = 18;
const INFO_GAP: i32 = 20;
const INFO_EDGE: Gray4 = Gray4::new(8);

/// The whole panel, the area the lock screen fills.
pub const PANEL: Rectangle = Rectangle::new(Point::zero(), SCREEN_SIZE);

pub fn lock<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, lock: Option<&Lock>) {
    match lock {
        Some(Lock::Book { cover, percent, chapter, page }) => {
            picture(frame, cover);
            info(frame, *percent, chapter, *page);
        }
        Some(Lock::Picture(image)) => picture(frame, image),
        Some(Lock::Art) | None => art(frame),
    }
}

/// `image` centered on the dark backdrop.
fn picture<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, image: &Image) {
    let size = image.size();
    let at = Point::new((SCREEN_SIZE.width.saturating_sub(size.width) / 2) as i32, (SCREEN_SIZE.height.saturating_sub(size.height) / 2) as i32);
    frame.paint(|t| {
        if size != SCREEN_SIZE {
            t.fill_solid(&PANEL, BACKDROP)?;
        }
        image.draw(t, at)
    });
}

/// The floating panel near the bottom: "38%", the chapter title, "12/30".
fn info<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, percent: u8, chapter: &str, page: Option<(u32, u32)>) {
    let (small, big) = (&text::REGULAR_26, &text::BOLD_38);
    let height = big.line_height() + 2 * INFO_PAD_Y;
    let width = SCREEN_SIZE.width as i32 - 2 * INFO_SIDE;
    let area = Rectangle::new(Point::new(INFO_SIDE, SCREEN_SIZE.height as i32 - INFO_BOTTOM - height), Size::new(width as u32, height as u32));
    frame.paint(|t| gfx::outline_rounded(t, area, RADIUS, 1, INFO_EDGE, TINT));
    let mut pct = Buf::<8>::new();
    pct.write_cut(format_args!("{percent}%"));
    let mut pages = Buf::<24>::new();
    if let Some((at, of)) = page {
        pages.write_cut(format_args!("{at}/{of}"));
    }
    let left = area.top_left.x + INFO_PAD_X;
    let right = area.top_left.x + width - INFO_PAD_X;
    // Small text sits on the big text's baseline, as `align-items: baseline`.
    let baseline = area.top_left.y + INFO_PAD_Y + big.baseline();
    let small_top = baseline - small.baseline();
    let pct_w = small.width(pct.as_str());
    let pages_w = small.width(pages.as_str());
    frame.text(small, pct.as_str(), Point::new(left, small_top), pct_w as u32, Align::Left, INK);
    frame.text(small, pages.as_str(), Point::new(right - pages_w, small_top), pages_w as u32, Align::Left, INK);
    let middle_left = left + pct_w + INFO_GAP;
    let middle_right = right - if pages_w > 0 { pages_w + INFO_GAP } else { 0 };
    let middle = (middle_right - middle_left).max(0) as u32;
    frame.text(big, chapter, Point::new(middle_left, area.top_left.y + INFO_PAD_Y), middle, Align::Center, INK);
}

/// The built-in art, a placeholder until it's designed: the Kinda mark (a
/// black rounded square with three white lines, `02-boot.html`) and the
/// word mark under it.
fn art<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    // The mark's 120-unit drawing at 2.5 px a unit.
    const UNIT: i32 = 5;
    let side = 100 * UNIT / 2;
    let word = &text::BOLD_38;
    let top = (SCREEN_SIZE.height as i32 - side - 28 - word.line_height()) / 2;
    let left = (SCREEN_SIZE.width as i32 - side) / 2;
    let mark = Rectangle::new(Point::new(left, top), Size::new(side as u32, side as u32));
    frame.paint(|t| {
        t.fill_solid(&PANEL, PAPER)?;
        gfx::fill_rounded(t, mark, (22 * UNIT / 2) as u32, INK)?;
        // Lines at y 40, 60 and 80 of the mark's 10..110, from x 30 to 90 (70 for the last).
        let stroke = 7 * UNIT / 2;
        for (y, end) in [(40, 90), (60, 90), (80, 70)] {
            let line = Rectangle::new(
                Point::new(left + (30 - 10) * UNIT / 2 - stroke / 2, top + (y - 10) * UNIT / 2 - stroke / 2),
                Size::new(((end - 30) * UNIT / 2 + stroke) as u32, stroke as u32),
            );
            gfx::fill_rounded(t, line, (stroke / 2) as u32, PAPER)?;
        }
        Ok(())
    });
    frame.text(word, s::KINDA, Point::new(0, top + side + 28), SCREEN_SIZE.width, Align::Center, INK);
}

/// "10 min", or "Never" for 0.
fn minutes(min: u16) -> Buf<16> {
    let mut out = Buf::<16>::new();
    if min == 0 {
        out.write_cut(format_args!("{}", s::NEVER));
    } else {
        out.write_cut(format_args!("{min} {}", s::MIN));
    }
    out
}

/// Power settings: sleep after, what the lock screen shows, how the cover fills it.
pub fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, power: Power) {
    strip(frame, false);
    frame.header(s::POWER, true);
    let after = minutes(power.sleep_after_min);
    frame.row(&Row::link(s::SLEEP_AFTER, open(Screen::SleepAfter)).value(after.as_str()), true);
    let lock_on = match power.lock {
        LockSource::Book => 0,
        LockSource::Image => 1,
        LockSource::Art => 2,
    };
    let lock_actions = [LockSource::Book, LockSource::Image, LockSource::Art].map(Action::SetLock);
    frame.choice(s::LOCK_SHOWS, &s::LOCK_SOURCES, lock_on, &lock_actions, true);
    let fit_on = match power.cover {
        Fit::Crop => 0,
        Fit::Fit => 1,
    };
    frame.choice(s::BOOK_COVER, &s::COVER_FITS, fit_on, &[Action::SetCoverFit(Fit::Crop), Action::SetCoverFit(Fit::Fit)], false);
    // The note at the foot (`note(..., foot=True)`).
    let p = &text::REGULAR_26;
    let lines = p.wrap(s::LOCK_NOTE, CONTENT_WIDTH as i32, 4).count() as i32;
    let area = frame.take_bottom((lines * p.line_height() + 32) as u32);
    let mut y = area.top_left.y + 16;
    for line in p.wrap(s::LOCK_NOTE, CONTENT_WIDTH as i32, 4) {
        frame.text(p, line, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
        y += p.line_height();
    }
}

/// The choices of "Sleep after", one checked.
pub fn sleep_after<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, power: Power) {
    strip(frame, false);
    frame.header(s::SLEEP_AFTER, true);
    let labels = SLEEP_AFTER_MIN.map(minutes);
    let rows: Vec<Row<'_>> = labels
        .iter()
        .zip(SLEEP_AFTER_MIN)
        .map(|(label, min)| Row::choice(label.as_str(), Action::SetSleepAfter(min), min == power.sleep_after_min))
        .collect();
    frame.rows(&rows);
}
