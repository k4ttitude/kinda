//! The reader page (`06-reader-page.html`): the book's text in the text
//! area, the status bar above and below it, and the touch areas Controls
//! sets (by default the left third turns back, the right third forward,
//! the middle opens the menu).


use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{
    Ctx, Page,
    statusbar::{bar_font, draw_bar},
};
use crate::{
    SCREEN_SIZE,
    controls::TapCommand,
    gfx::{
        INK,
        text::{self, Align, Buf},
    },
    clock::civil,
    nav::Action,
    reader::Reader,
    ruled,
    stats::{Pace, Timestamp},
    statusbar::{self, Battery, Date, ReaderState, Time, Weekday},
    view::Frame,
};

/// Status bar text tops, from `design/kinda.css` (`.sbar.top`,
/// `.sbar.bottom`).
const TOP_BAR: i32 = 12;
const BOTTOM_BAR: i32 = 14;

pub fn page<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>) {
    page_under(frame, reader, ctx);
    let controls = &ctx.controls;
    for (rect, area) in controls.layout.zones(SCREEN_SIZE) {
        let action = match controls.tap(area) {
            TapCommand::Run(command) => Action::Run(command),
            TapCommand::Menu => Action::Menu(true),
        };
        frame.tappable(rect, action);
    }
}

/// The page as drawn, with no tap zones: under the menu and go to, with its
/// Ruled Lines when they're on.
/// Draws nothing when the page is kept from the last frame.
pub fn page_under<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>) {
    match ctx.page {
        Page::Draw => {}
        Page::Kept => return,
    }
    frame.paint(|t| ruled::draw_with_text(reader.line_boxes(), ctx.ruled, reader.area(), t, |t| reader.draw(t)));
    status_bar(frame, reader, ctx.status_bar, ctx.now, ctx.pace);
}

/// What the status bar engine gets about the page. `now` is the RTC time,
/// `None` while it isn't set: the bar then shows `--:--`. `pace` gives the
/// time left, `None` while there's too little reading to tell.
pub fn state(reader: &Reader, battery: Option<Battery>, now: Option<Timestamp>, pace: Option<Pace>) -> ReaderState<'_> {
    let (page, pages) = reader.page_in_chapter();
    let (chapter_left, book_left) = reader.pages_left();
    ReaderState {
        book_title: &reader.book().title,
        chapter_title: reader.chapter_title().unwrap_or(""),
        page_in_chapter: page as u32 + 1,
        pages_in_chapter: pages as u32,
        page: reader.book().stable_page(reader.position()),
        book_progress: reader.progress(),
        chapter_progress: (page + 1) as f32 / pages as f32,
        // Anything here that changes without a `mark` (the clock, the pace)
        // must be in `PageKey` in `nav/prerender.rs`, or a page drawn ahead
        // shows the old value.
        minutes_left_in_chapter: pace.map(|p| p.minutes_for(chapter_left)),
        minutes_left_in_book: pace.zip(book_left).map(|(p, left)| p.minutes_for(left)),
        battery,
        time: now.and_then(time_of_day),
        date: now.and_then(date),
    }
}

/// 2000-01-01, day 0 of `Timestamp`, was a Saturday.
const WEEKDAYS: [Weekday; 7] = [
    Weekday::Saturday,
    Weekday::Sunday,
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
];

/// The hour and minute of `now`. Always `Some`; an `Option` so a value
/// that didn't fit would show `--:--`, not a wrong time.
fn time_of_day(now: Timestamp) -> Option<Time> {
    let seconds = now.0 % Timestamp::DAY;
    Some(Time {
        hour: u8::try_from(seconds / Timestamp::HOUR).ok()?,
        minute: u8::try_from(seconds % Timestamp::HOUR / Timestamp::MINUTE).ok()?,
    })
}

/// The month, day and weekday of `now`.
fn date(now: Timestamp) -> Option<Date> {
    let day = now.day();
    let (_, month, day_of_month) = civil(day);
    let weekday = *WEEKDAYS.get(usize::try_from(day % 7).ok()?)?;
    Some(Date { month, day: day_of_month, weekday })
}

/// The status bar from exercise 1's engine, with the config `Ui` keeps
/// parsed. Without the engine, only the page in the chapter, centered at the
/// bottom.
fn status_bar<D: DrawTarget<Color = Gray4>>(
    frame: &mut Frame<'_, D>,
    reader: &Reader,
    config: &statusbar::Config,
    now: Option<Timestamp>,
    pace: Option<Pace>,
) {
    let area = reader.area();
    let (left, width) = (area.top_left.x, area.size.width);
    let screen_h = SCREEN_SIZE.height as i32;
    let battery = frame.battery();
    frame.paint(|t| {
        if !statusbar::IMPLEMENTED {
            let font = &text::REGULAR_22;
            let (page, pages) = reader.page_in_chapter();
            let mut label = Buf::<24>::new();
            // Fits: two numbers of at most 6 digits.
            label.write_cut(format_args!("{} / {}", page + 1, pages));
            let baseline = screen_h - BOTTOM_BAR - font.line_height() + font.baseline();
            return font.draw_line(t, label.as_str(), Point::new(left, baseline), width, Align::Center, INK);
        }
        let rendered = config.render(&state(reader, battery, now, pace));
        if let Some(bar) = &rendered.top {
            draw_bar(t, bar, left, width, TOP_BAR)?;
        }
        if let Some(bar) = &rendered.bottom {
            // Each bar has its own font, so the bottom one sits by its own height.
            let top = screen_h - BOTTOM_BAR - bar_font(bar.text_size).line_height();
            draw_bar(t, bar, left, width, top)?;
        }
        Ok(())
    });
}
