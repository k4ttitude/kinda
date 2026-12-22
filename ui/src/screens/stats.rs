//! Reading stats: today, the last 7 days and the totals (`12-stats.html`),
//! the books read (`12-stats-books.html`), the daily goal's choices, and
//! home's heatmap of the last 18 weeks.

use alloc::string::String;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Ctx, open, strip};
use crate::{
    clock::civil,
    gfx::{
        self, INK, Icon, PAPER, TINT,
        text::{self, Align, Buf},
    },
    nav::{Action, Screen},
    stats::{BookRead, Timestamp, Tracker},
    storage::StorageError,
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, RADIUS, Row},
};

/// Books on one page of the list.
pub const STATS_ROWS: usize = 6;

/// A book on the stats screen.
#[derive(Clone, Debug)]
pub struct StatsBook {
    pub title: String,
    pub book: BookRead,
    /// Marked finished, here or in its progress file.
    pub finished: bool,
    /// How far it's read, 0.0 to 1.0, if a place is saved.
    pub progress: Option<f32>,
}

/// The daily goals to pick from, in minutes; 0 is none.
pub const GOALS_MIN: [u16; 8] = [0, 10, 15, 20, 30, 45, 60, 90];

/// "42 min", "3 h 12 min", or "3 h".
fn duration(minutes: u64) -> Buf<32> {
    let mut out = Buf::new();
    match (minutes / 60, minutes % 60) {
        (0, m) => out.write_cut(format_args!("{m} {}", s::MIN)),
        (h, 0) => out.write_cut(format_args!("{h} {}", s::HOURS)),
        (h, m) => out.write_cut(format_args!("{h} {} {m} {}", s::HOURS, s::MIN)),
    }
    out
}

/// "1 day" or "6 days".
fn count(n: u32, [one, many]: [&str; 2]) -> Buf<24> {
    let mut out = Buf::new();
    out.write_cut(format_args!("{n} {}", if n == 1 { one } else { many }));
    out
}

/// The day of the week `day` (`Timestamp::day`) is, 0 for Monday. Day 0,
/// 2000-01-01, was a Saturday.
fn weekday(day: u64) -> usize {
    // Fits: 0 to 6.
    (day % 7 + 5) as usize % 7
}

pub fn screen<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, ctx: &Ctx<'_>, page: u16, books: &[StatsBook]) {
    strip(frame, false);
    frame.header(s::READING_STATS, true);
    let Some(stats) = ctx.stats else {
        let why = if ctx.stats_error == Some(StorageError::TooBig) { s::STATS_TOO_BIG } else { s::CARD_ERROR };
        frame.empty(Icon::Alert, s::SD_CARD, why);
        return;
    };
    // Fits: the tracker keeps a few hundred books.
    let pages = 1 + stats.book_count().div_ceil(STATS_ROWS) as u16;
    if pages > 1 {
        frame.pager(page, pages);
    }
    if page > 0 {
        frame.group(s::PER_BOOK, None);
        for (i, book) in books.iter().enumerate() {
            book_row(frame, book, i + 1 < books.len());
        }
        return;
    }
    match ctx.now {
        Some(now) => {
            today(frame, stats, now);
            week(frame, stats, now);
        }
        None => no_clock(frame),
    }
    totals(frame, stats, ctx.now);
}

/// A big number over what it counts, in a column of half the width (`stat`).
fn stat<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, at: Point, value: &str, label: &str) {
    let (big, small) = (&text::BOLD_38, &text::REGULAR_26);
    let width = CONTENT_WIDTH / 2;
    frame.text(big, value, at, width, Align::Left, INK);
    frame.text(small, label, at + Point::new(0, big.line_height()), width, Align::Left, INK);
}

/// The height of a `stat`. Fits: two lines of text.
fn stat_height() -> u32 {
    (text::BOLD_38.line_height() + text::REGULAR_26.line_height()) as u32
}

/// Today's minutes and pages, and the daily goal with a bar of how much of
/// it is read.
fn today<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stats: &Tracker, now: Timestamp) {
    const TOP: i32 = 24;
    let today = stats.today(now);
    let area = frame.take(TOP as u32 + stat_height() + 8);
    let at = Point::new(LEFT, area.top_left.y + TOP);
    stat(frame, at, duration(u64::from(today.minutes)).as_str(), s::READ_TODAY);
    let mut pages = Buf::<16>::new();
    pages.write_cut(format_args!("{}", today.pages));
    stat(frame, at + Point::new(CONTENT_WIDTH as i32 / 2, 0), pages.as_str(), s::PAGES_TODAY);

    let goal = stats.goal_min();
    let mut value = Buf::<32>::new();
    if goal == 0 {
        value.write_cut(format_args!("{}", s::OFF));
    } else {
        value.write_cut(format_args!("{} {} {goal} {}", today.minutes, s::OF, s::MIN));
    }
    frame.row(&Row::link(s::DAILY_GOAL, open(Screen::StatsGoal)).value(value.as_str()), false);
    if goal > 0 {
        let area = frame.take(BAR + 8);
        let read = CONTENT_WIDTH * today.minutes.min(u32::from(goal)) / u32::from(goal);
        let bar = Rectangle::new(Point::new(LEFT, area.top_left.y), Size::new(read, BAR));
        frame.paint(|t| gfx::fill_rounded(t, bar, 2, INK));
    }
}

/// A progress bar's height: only the read part is drawn (design rule 19).
const BAR: u32 = 8;

/// The tallest bar of the week, its number above it and its day below.
const WEEK_BAR: u32 = 170;
/// Minutes the tallest bar stands for at least, so one short day doesn't
/// fill the chart.
const WEEK_SCALE_MIN: u32 = 30;

/// A bar for each of the last 7 days, today last, and a line at the goal.
fn week<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stats: &Tracker, now: Timestamp) {
    const BAR_WIDTH: u32 = 52;
    let minutes = stats.week(now);
    let goal = u32::from(stats.goal_min());
    let scale = minutes.iter().copied().fold(goal.max(WEEK_SCALE_MIN), u32::max);
    // Fits: at most `WEEK_BAR`.
    let height = |minutes: u32| (u64::from(minutes) * u64::from(WEEK_BAR) / u64::from(scale)) as u32;

    frame.group(s::LAST_7_DAYS, None);
    let font = &text::REGULAR_22;
    // Fits: one line of text.
    let line = font.line_height() as u32;
    let area = frame.take(line + 6 + WEEK_BAR + 6 + line);
    let base = area.top_left.y + (line + 6 + WEEK_BAR) as i32;
    let step = CONTENT_WIDTH / 7;
    // First, so the bars and their numbers go over it.
    if goal > 0 {
        let y = base - height(goal) as i32;
        frame.paint(|t| gfx::dotted_line(t, LEFT, y, CONTENT_WIDTH, INK));
    }
    for (i, &m) in (0u32..).zip(&minutes) {
        // Fits: positions on the screen.
        let cell = LEFT + (i * step) as i32;
        let h = height(m);
        let top = base - h as i32;
        let bar = Rectangle::new(Point::new(cell + (step - BAR_WIDTH) as i32 / 2, top), Size::new(BAR_WIDTH, h));
        if m > 0 {
            frame.paint(|t| t.fill_solid(&bar, INK));
            let mut value = Buf::<16>::new();
            value.write_cut(format_args!("{m}"));
            // Its own white box: the goal's line may run behind it.
            let at = Point::new(cell, top - 6 - line as i32);
            let width = font.width(value.as_str()) as u32 + 8;
            let clear = Rectangle::new(at + Point::new((step.saturating_sub(width) / 2) as i32, 0), Size::new(width, line));
            frame.paint(|t| t.fill_solid(&clear, PAPER));
            frame.text(font, value.as_str(), at, step, Align::Center, INK);
        }
        let day = now.day().saturating_sub(u64::from(6 - i));
        frame.text(font, s::DAY_LETTERS[weekday(day)], Point::new(cell, base + 6), step, Align::Center, INK);
    }
    let baseline = Rectangle::new(Point::new(LEFT, base), Size::new(CONTENT_WIDTH, 2));
    frame.paint(|t| t.fill_solid(&baseline, INK));
}

/// In place of today and the week while the clock isn't set.
fn no_clock<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    const HEIGHT: u32 = 440;
    let area = frame.take(HEIGHT);
    frame.empty_in(area, Icon::Stats, s::NO_CLOCK_TITLE, s::NO_CLOCK_STATS, 0);
    frame.tappable(area, open(Screen::DateTime));
}

fn totals<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stats: &Tracker, now: Option<Timestamp>) {
    const TOP: i32 = 16;
    const GAP: i32 = 20;
    frame.group(s::TOTALS, None);
    let area = frame.take(TOP as u32 + 2 * stat_height() + GAP as u32);
    let left = Point::new(LEFT, area.top_left.y + TOP);
    let right = left + Point::new(CONTENT_WIDTH as i32 / 2, 0);
    // Fits: a line of the screen.
    let below = Point::new(0, stat_height() as i32 + GAP);

    stat(frame, left, duration(stats.total_minutes()).as_str(), s::READ_IN_TOTAL);
    let mut finished = Buf::<16>::new();
    finished.write_cut(format_args!("{}", stats.finished()));
    stat(frame, right, finished.as_str(), s::BOOKS_FINISHED);
    // Days mean nothing without a clock.
    let Some(now) = now else { return };
    stat(frame, left + below, count(stats.streak(now), s::DAY_COUNT).as_str(), s::CURRENT_STREAK);
    let (_, _, day_of_month) = civil(now.day());
    let first = now.day().saturating_sub(u64::from(day_of_month.saturating_sub(1)));
    let mut active = Buf::<16>::new();
    active.write_cut(format_args!("{}", stats.active_days(first, now.day())));
    stat(frame, right + below, active.as_str(), s::ACTIVE_DAYS);
}

/// A book: its title, the time and sessions, then its pace and what's left.
fn book_row<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, shown: &StatsBook, divider: bool) {
    const HEIGHT: u32 = 140;
    let area = frame.take(HEIGHT);
    let book = &shown.book;
    let mut time = Buf::<64>::new();
    time.write_cut(format_args!("{} · {}", duration(u64::from(book.minutes)).as_str(), count(book.sessions, s::SESSION_COUNT).as_str()));
    let mut rest = Buf::<64>::new();
    match book.pace() {
        Some(pace) => rest.write_cut(format_args!("{} {}", pace.pages_per_hour(), s::PAGES_PER_HOUR)),
        None => rest.write_cut(format_args!("{}", count(book.pages, s::PAGE_COUNT).as_str())),
    }
    if shown.finished {
        rest.write_cut(format_args!(" · {}", s::FINISHED));
    } else if let Some(left) = book.minutes_left() {
        rest.write_cut(format_args!(" · {} {}", duration(u64::from(left)).as_str(), s::LEFT_OF_BOOK));
    } else if let Some(progress) = shown.progress {
        // Fits: 0 to 100.
        rest.write_cut(format_args!(" · {}%", (progress.clamp(0.0, 1.0) * 100.0) as u32));
    }
    let (title, small) = (&text::BOLD_30, &text::REGULAR_26);
    let lines = title.line_height() + 2 * small.line_height();
    let mut y = area.top_left.y + (HEIGHT as i32 - lines) / 2;
    frame.text(title, &shown.title, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
    y += title.line_height();
    for line in [&time, &rest] {
        frame.text(small, line.as_str(), Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
        y += small.line_height();
    }
    if divider {
        frame.paint(|t| gfx::dotted_line(t, LEFT, area.top_left.y + HEIGHT as i32 - 1, CONTENT_WIDTH, INK));
    }
}

/// The choices of "Daily goal", one checked.
pub fn goal<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stats: Option<&Tracker>) {
    strip(frame, false);
    frame.header(s::DAILY_GOAL, true);
    let current = stats.map_or(0, Tracker::goal_min);
    for (i, goal) in GOALS_MIN.into_iter().enumerate() {
        let mut label = Buf::<16>::new();
        if goal == 0 {
            label.write_cut(format_args!("{}", s::OFF));
        } else {
            label.write_cut(format_args!("{goal} {}", s::MIN));
        }
        frame.row(&Row::choice(label.as_str(), Action::SetGoal(goal), goal == current), i + 1 < GOALS_MIN.len());
    }
}

const WEEKS: u64 = 18;
const CELL: u32 = 28;
const CELL_GAP: i32 = 4;

/// The gray a day's reading gets: white for none, darker with more minutes.
fn heat_gray(minutes: u32) -> Gray4 {
    Gray4::new(match minutes {
        0 => 15,
        1..=14 => 12,
        15..=29 => 9,
        30..=59 => 6,
        _ => 3,
    })
}

/// The minutes read on each of the last 18 weeks' days, for `heatmap`:
/// `week` 0 is the oldest, `day` 0 Monday. `None` is a day still to come.
fn heat(stats: Option<&Tracker>, now: Option<Timestamp>, week: u64, day: u64) -> Option<u32> {
    // Without a clock no day is today: an empty grid.
    let (Some(stats), Some(now)) = (stats, now) else { return Some(0) };
    let today = now.day();
    // Fits: 0 to 6.
    let after_first = (weekday(today) as u64 + 7 * (WEEKS - 1)).checked_sub(7 * week + day)?;
    Some(today.checked_sub(after_first).map_or(0, |day| stats.day(day).minutes))
}

/// 18 weeks of reading on a light panel, with a legend. Grays are fine:
/// drawn once with home, never changed by a tap.
pub fn heatmap<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stats: Option<&Tracker>, now: Option<Timestamp>) {
    let legend_font = &text::REGULAR_22;
    let cells_height = 7 * CELL as i32 + 6 * CELL_GAP;
    let height = 20 + cells_height + 14 + legend_font.line_height() + 16;
    let area = frame.take(height as u32);
    let panel = Rectangle::new(Point::new(LEFT, area.top_left.y), Size::new(CONTENT_WIDTH, height as u32));
    frame.tappable(panel, open(Screen::Stats { page: 0 }));
    frame.paint(|t| {
        gfx::fill_rounded(t, panel, RADIUS, TINT)?;
        let origin = panel.top_left + Point::new(20, 20);
        let step = CELL as i32 + CELL_GAP;
        for week in 0..WEEKS {
            for day in 0..7 {
                if let Some(minutes) = heat(stats, now, week, day) {
                    // Fits: 18 columns of 7.
                    let cell = Rectangle::new(origin + Point::new(week as i32 * step, day as i32 * step), Size::new(CELL, CELL));
                    gfx::fill_rounded(t, cell, 5, heat_gray(minutes))?;
                }
            }
        }
        // Legend, right-aligned: "Less", five swatches, "More".
        let right = panel.top_left.x + panel.size.width as i32 - 20;
        let top = origin.y + cells_height + 14;
        let baseline = top + legend_font.baseline();
        let swatch = 22;
        let more_x = right - legend_font.width(s::MORE_LEGEND);
        let on_panel = text::Paint::on(INK, TINT);
        legend_font.draw(t, s::MORE_LEGEND, Point::new(more_x, baseline), on_panel)?;
        let mut x = more_x - 6 - 5 * (swatch + 6) + 6;
        let swatch_top = top + (legend_font.line_height() - swatch) / 2;
        let less_x = x - 6 - legend_font.width(s::LESS);
        legend_font.draw(t, s::LESS, Point::new(less_x, baseline), on_panel)?;
        for minutes in [0, 10, 20, 45, 90] {
            let r = Rectangle::new(Point::new(x, swatch_top), Size::new(swatch as u32, swatch as u32));
            gfx::fill_rounded(t, r, 4, heat_gray(minutes))?;
            x += swatch + 6;
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clock::DateTime, stats::Event, storage::MemStorage};

    /// 2026-12-22, a Tuesday.
    const TUESDAY: u64 = 9852;

    #[test]
    fn weekdays_start_on_monday() {
        let at = |year, month, day| DateTime::new(year, month, day, 0, 0, 0).expect("a real date").timestamp().day();
        assert_eq!(at(2026, 12, 22), TUESDAY);
        assert_eq!([at(2026, 12, 21), TUESDAY, at(2026, 12, 27), 0].map(weekday), [0, 1, 6, 5]);
    }

    #[test]
    fn durations_and_counts_read_well() {
        let show = |m| String::from(duration(m).as_str());
        assert_eq!([show(0), show(59), show(60), show(192), show(5760)], ["0 min", "59 min", "1 h", "3 h 12 min", "96 h"]);
        assert_eq!(count(1, s::DAY_COUNT).as_str(), "1 day");
        assert_eq!(count(0, s::DAY_COUNT).as_str(), "0 days");
    }

    #[test]
    fn the_heatmap_ends_this_week() {
        let mut card = MemStorage::default();
        let mut stats = Tracker::load(&mut card).expect("loads");
        // Today, yesterday, and the first Monday on the map.
        for (days_ago, minutes) in [(0, 10), (1, 20), (17 * 7 + 1, 30)] {
            let at = Timestamp((TUESDAY - days_ago) * Timestamp::DAY);
            stats.record(Event::Opened { book: "/a.txt", at: Some(at) }, &mut card);
            stats.record(Event::Closed { book: "/a.txt", at: Some(at.plus_minutes(minutes)) }, &mut card);
        }
        let now = Some(Timestamp(TUESDAY * Timestamp::DAY));
        let cell = |week, day| heat(Some(&stats), now, week, day);
        assert_eq!((cell(17, 1), cell(17, 0), cell(0, 0)), (Some(10), Some(20), Some(30)));
        assert_eq!((cell(17, 2), cell(17, 6), cell(16, 6)), (None, None, Some(0)), "Wednesday is still to come");
        // Without a clock or a card: a full, empty grid.
        assert_eq!((heat(Some(&stats), None, 17, 6), heat(None, now, 17, 6)), (Some(0), Some(0)));
        // Close after 2000-01-01 there are no days before it.
        assert_eq!(heat(Some(&stats), Some(Timestamp(0)), 0, 0), Some(0));
    }
}
