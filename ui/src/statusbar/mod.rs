//! The status bar engine: turns a status bar config (text, see `io::DEFAULT`
//! and the format at the top of `tests.rs`) into what the reader draws, and
//! prints a config back as text so it can be saved. Written as the user's
//! exercise 1.
//!
//! - `Item`: one variant per status bar item. Names in the config are
//!   snake_case: `clock`, `date`, `battery`, `battery_icon`,
//!   `battery_percent`, `book_title`, `chapter_title`, `page_in_chapter`,
//!   `page`, `book_percent`, `chapter_percent`, `chapter_time_left`,
//!   `book_time_left`, and `progress_bar(<thickness>[/track][/<max width>])`.
//!   The max width is newer than the format in `tests.rs`: see `width/tests.rs`.
//! - `Config`: the parsed config, a top and a bottom bar. `FromStr` parses
//!   it and `Display` prints it (both in `parse.rs`).
//! - `Config::render`: config plus reader state to a `Rendered`, the pieces
//!   `screens::statusbar::draw_bar` draws.
//!
//! The reader and the settings preview parse the config once (`Ui` keeps
//! it) and call `render` on every draw.

mod edit;
mod io;
mod parse;
#[cfg(test)]
mod tests;
mod width;

use core::{fmt, fmt::Write as _, mem, str::FromStr};

use alloc::{format, string::String, vec::Vec};
pub use edit::*;
pub use io::*;
pub use width::MaxWidth;

/// The engine works, so the reader and the settings screen use it. `false`
/// would bring back their placeholders (a plain page number at the bottom).
pub const IMPLEMENTED: bool = true;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ProgressBarStyle {
    thickness: Thickness,
    track: bool,
    max_width: MaxWidth,
}

/// One thing the status bar can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Clock,
    Date,
    Battery,
    BatteryIcon,
    BatteryPercent,
    BookTitle,
    ChapterTitle,
    PageInChapter,
    Page,
    BookPercent,
    ChapterPercent,
    ChapterTimeLeft,
    BookTimeLeft,
    ProgressBar(ProgressBarStyle),
}

/// A status bar config: the top and the bottom bar. Both always exist; a
/// bar's `shown` says whether it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    top: BarConfig,
    bottom: BarConfig
}

/// One bar's settings and the items in each slot, as its config line says.
#[derive(Clone, Debug, PartialEq)]
pub struct BarConfig {
    shown: bool,
    text_size: TextSize,
    separators: bool,
    left: Vec<Item>,
    center: Vec<Item>,
    right: Vec<Item>,
}

/// Why a config or an item name didn't parse.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    message: String
}

impl fmt::Display for Thickness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Thickness::Thin => "thin",
            Thickness::Normal => "normal",
            Thickness::Thick => "thick",
        })
    }
}

impl FromStr for Thickness {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "thin" => Ok(Thickness::Thin),
            "normal" => Ok(Thickness::Normal),
            "thick" => Ok(Thickness::Thick),
            other => Err(ParseError { message: format!("invalid thickness {other:?}")})
        }
    }
}

impl FromStr for Item {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "clock" => Ok(Item::Clock),
            "date" => Ok(Item::Date),
            "battery" => Ok(Item::Battery),
            "battery_icon" => Ok(Item::BatteryIcon),
            "battery_percent" => Ok(Item::BatteryPercent),
            "book_title" => Ok(Item::BookTitle),
            "chapter_title" => Ok(Item::ChapterTitle),
            "page_in_chapter" => Ok(Item::PageInChapter),
            "page" => Ok(Item::Page),
            "book_percent" => Ok(Item::BookPercent),
            "chapter_percent" => Ok(Item::ChapterPercent),
            "chapter_time_left" => Ok(Item::ChapterTimeLeft),
            "book_time_left" => Ok(Item::BookTimeLeft),
            "progress_bar" => Ok(Item::ProgressBar(ProgressBarStyle::default())),

            _ if let Some(style) = s.strip_circumfix("progress_bar(",")")
            => {
                // The message names the whole item, so a config error shows
                // the word the user wrote.
                let bad = |why: &dyn fmt::Display| ParseError {
                    message: format!("invalid progress bar {s:?}: {why}"),
                };
                let mut parts = style.split('/');
                let thickness = Thickness::from_str(parts.next().unwrap_or_default()).map_err(|e| bad(&e))?;
                let (mut track, mut max_width) = (false, None);
                for part in parts {
                    let repeated = match part {
                        "track" => mem::replace(&mut track, true),
                        width => {
                            let width = MaxWidth::from_str(width)
                                .map_err(|_| bad(&"only /track and a width of /50%, /60% and so on to /100% may follow the thickness"))?;
                            max_width.replace(width).is_some()
                        }
                    };
                    if repeated {
                        return Err(bad(&"the track and the width go in once each"));
                    }
                }
                Ok(Item::ProgressBar(ProgressBarStyle { thickness, track, max_width: max_width.unwrap_or_default() }))
            },

            other => Err(ParseError { message: format!("invalid item {other:?}")})
        }
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Item::Clock => "clock",
            Item::Date => "date",
            Item::Battery => "battery",
            Item::BatteryIcon => "battery_icon",
            Item::BatteryPercent => "battery_percent",
            Item::BookTitle => "book_title",
            Item::ChapterTitle => "chapter_title",
            Item::PageInChapter => "page_in_chapter",
            Item::Page => "page",
            Item::BookPercent => "book_percent",
            Item::ChapterPercent => "chapter_percent",
            Item::ChapterTimeLeft => "chapter_time_left",
            Item::BookTimeLeft => "book_time_left",
            Item::ProgressBar(style) => {
                write!(f, "progress_bar({}{}", style.thickness, if style.track { "/track" } else { "" })?;
                if style.max_width != MaxWidth::Full {
                    write!(f, "/{}", style.max_width)?;
                }
                return f.write_str(")")
            },
        };
        f.write_str(name)
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Default for BarConfig {
    /// A bar with no line, or an empty `top:` line: shown, medium text, no
    /// separators, empty slots.
    fn default() -> Self {
        BarConfig {
            shown: true,
            text_size: TextSize::Medium,
            separators: false,
            left: Vec::new(),
            center: Vec::new(),
            right: Vec::new(),
        }
    }
}

impl Config {
    /// What the status bar shows for this config and `state`.
    pub fn render(&self, state: &ReaderState<'_>) -> Rendered {
        Rendered { top: self.top.render(state), bottom: self.bottom.render(state) }
    }

    /// Whether a shown bar holds a battery item, so a new battery reading
    /// changes what the page shows.
    pub fn shows_battery(&self) -> bool {
        self.shows(|item| matches!(item, Item::Battery | Item::BatteryIcon | Item::BatteryPercent))
    }

    /// Whether a shown bar holds the clock, so the page changes each minute.
    pub fn shows_clock(&self) -> bool {
        self.shows(|item| matches!(item, Item::Clock))
    }

    /// Whether a shown bar holds the date, so the page changes each day.
    pub fn shows_date(&self) -> bool {
        self.shows(|item| matches!(item, Item::Date))
    }

    /// Whether a shown bar holds an item `wanted` picks.
    fn shows(&self, wanted: impl Fn(&Item) -> bool) -> bool {
        [&self.top, &self.bottom]
            .into_iter()
            .filter(|bar| bar.shown)
            .any(|bar| bar.left.iter().chain(&bar.center).chain(&bar.right).any(&wanted))
    }
}

impl BarConfig {
    /// `None` when the bar is hidden.
    fn render(&self, state: &ReaderState<'_>) -> Option<Bar> {
        self.shown.then(|| Bar {
            left: render_slot(&self.left, state),
            center: render_slot(&self.center, state),
            right: render_slot(&self.right, state),
            text_size: self.text_size,
            separators: self.separators,
        })
    }
}

/// A slot's items, joined with `" · "`, or one space next to a progress bar.
/// Items that show nothing are skipped with their joiner.
fn render_slot(items: &[Item], state: &ReaderState<'_>) -> Slot {
    let mut out = SlotText::default();
    // Whether the last item shown was a progress bar; `None` before the first.
    let mut last_was_bar = None;
    for &item in items {
        if !item.shows(state) {
            continue;
        }
        let is_bar = matches!(item, Item::ProgressBar(_));
        if let Some(last_was_bar) = last_was_bar {
            out.text.push_str(if last_was_bar || is_bar { " " } else { " · " });
        }
        item.render(state, &mut out);
        last_was_bar = Some(is_bar);
    }
    out.finish()
}

/// Builds a slot's pieces, writing neighbouring text into one `Text` piece,
/// so a slot of plain items costs one `String`.
#[derive(Default)]
struct SlotText {
    pieces: Vec<Piece>,
    /// Text not yet pushed as a piece.
    text: String,
}

impl SlotText {
    fn write(&mut self, args: fmt::Arguments<'_>) {
        // Writing to a `String` fails only if a `Display` impl does, and
        // these write integers and `&str`s.
        #[expect(clippy::let_underscore_must_use, reason = "writing to a String can't fail")]
        let _ = self.text.write_fmt(args);
    }

    /// A piece that isn't text, after the text so far.
    fn piece(&mut self, piece: Piece) {
        self.flush();
        self.pieces.push(piece);
    }

    fn flush(&mut self) {
        if !self.text.is_empty() {
            self.pieces.push(Piece::Text(mem::take(&mut self.text)));
        }
    }

    fn finish(mut self) -> Slot {
        self.flush();
        Slot(self.pieces)
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MINUTES_PER_HOUR: u32 = 60;

impl Item {
    /// Whether the item shows anything: an unreadable battery and an empty
    /// title show nothing, and leave no joiner.
    fn shows(self, state: &ReaderState<'_>) -> bool {
        match self {
            Item::Battery | Item::BatteryIcon | Item::BatteryPercent => state.battery.is_some(),
            Item::BookTitle => !state.book_title.is_empty(),
            Item::ChapterTitle => !state.chapter_title.is_empty(),
            Item::Clock
            | Item::Date
            | Item::PageInChapter
            | Item::Page
            | Item::BookPercent
            | Item::ChapterPercent
            | Item::ChapterTimeLeft
            | Item::BookTimeLeft
            | Item::ProgressBar(_) => true,
        }
    }

    fn render(self, state: &ReaderState<'_>, out: &mut SlotText) {
        match self {
            Item::Clock => match state.time {
                Some(Time { hour, minute }) => out.write(format_args!("{hour:02}:{minute:02}")),
                None => out.text.push_str("--:--"),
            },
            Item::Date => {
                // The month comes from the RTC: one out of range shows as unset.
                let month = state.date.and_then(|d| Some((d, *MONTHS.get(usize::from(d.month).checked_sub(1)?)?)));
                match month {
                    Some((date, month)) => {
                        out.write(format_args!("{} {} {month}", weekday_name(date.weekday), date.day));
                    }
                    None => out.text.push_str("--"),
                }
            }
            Item::Battery => {
                let Some(Battery { percent, charging }) = state.battery else { return };
                out.piece(Piece::BatteryIcon { percent, charging });
                out.write(format_args!(" {percent}%"));
            }
            Item::BatteryIcon => {
                let Some(Battery { percent, charging }) = state.battery else { return };
                out.piece(Piece::BatteryIcon { percent, charging });
            }
            Item::BatteryPercent => {
                let Some(Battery { percent, .. }) = state.battery else { return };
                out.write(format_args!("{percent}%"));
            }
            Item::BookTitle => out.text.push_str(state.book_title),
            Item::ChapterTitle => out.text.push_str(state.chapter_title),
            Item::PageInChapter => out.write(format_args!("{}/{}", state.page_in_chapter, state.pages_in_chapter)),
            Item::Page => out.write(format_args!("{}", state.page)),
            Item::BookPercent => out.write(format_args!("{}%", percent(state.book_progress))),
            Item::ChapterPercent => out.write(format_args!("{}%", percent(state.chapter_progress))),
            Item::ChapterTimeLeft => time_left(state.minutes_left_in_chapter, out),
            Item::BookTimeLeft => time_left(state.minutes_left_in_book, out),
            Item::ProgressBar(ProgressBarStyle { thickness, track, max_width }) => {
                let fraction = state.book_progress;
                out.piece(if max_width == MaxWidth::Full {
                    Piece::Progress { fraction, thickness, track }
                } else {
                    Piece::CappedProgress { fraction, thickness, track, max_width }
                });
            }
        }
    }
}

/// A fraction as a whole percent, rounded down: 99.9% read is not done.
fn percent(fraction: f32) -> u32 {
    // In 0.0..=100.0 after the clamp, so the cast truncates (rounds down)
    // and fits; a NaN casts to 0.
    (fraction.clamp(0.0, 1.0) * 100.0) as u32
}

/// `3 h 12 min`, `2 h`, `12 min`, or `--` with no estimate yet.
fn time_left(minutes: Option<u32>, out: &mut SlotText) {
    let Some(minutes) = minutes else {
        out.text.push_str("--");
        return;
    };
    let (hours, minutes) = (minutes / MINUTES_PER_HOUR, minutes % MINUTES_PER_HOUR);
    match (hours, minutes) {
        (0, minutes) => out.write(format_args!("{minutes} min")),
        (hours, 0) => out.write(format_args!("{hours} h")),
        (hours, minutes) => out.write(format_args!("{hours} h {minutes} min")),
    }
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Mon",
        Weekday::Tuesday => "Tue",
        Weekday::Wednesday => "Wed",
        Weekday::Thursday => "Thu",
        Weekday::Friday => "Fri",
        Weekday::Saturday => "Sat",
        Weekday::Sunday => "Sun",
    }
}

#[cfg(test)]
mod render_tests {
    use alloc::string::ToString;

    use super::*;

    fn state() -> ReaderState<'static> {
        ReaderState {
            book_title: "Emma",
            chapter_title: "",
            page_in_chapter: 1,
            pages_in_chapter: 2,
            page: 1,
            book_progress: 0.5,
            chapter_progress: 0.5,
            minutes_left_in_chapter: None,
            minutes_left_in_book: None,
            battery: None,
            time: None,
            date: Some(Date { month: 13, day: 1, weekday: Weekday::Monday }),
        }
    }

    fn slot(config: &str, state: &ReaderState<'_>) -> alloc::string::String {
        let config: Config = config.parse().expect("parses");
        config.render(state).top.expect("shown").left.to_string()
    }

    #[test]
    fn a_month_out_of_range_shows_as_unset() {
        assert_eq!(slot("top: left=date", &state()), "--");
        let zero = ReaderState { date: Some(Date { month: 0, day: 1, weekday: Weekday::Monday }), ..state() };
        assert_eq!(slot("top: left=date", &zero), "--");
    }

    #[test]
    fn an_empty_title_leaves_no_stray_dot() {
        assert_eq!(slot("top: left=book_title,chapter_title,page", &state()), "Emma · 1");
        assert_eq!(slot("top: left=chapter_title,page", &state()), "1");
    }

    #[test]
    fn shows_battery_only_for_a_shown_bar_with_a_battery_item() {
        let shows = |s: &str| s.parse::<Config>().expect("parses").shows_battery();
        assert!(shows(DEFAULT));
        assert!(shows("bottom: right=battery_percent"));
        assert!(shows("top: left=battery_icon"));
        assert!(!shows("top: left=clock right=progress_bar"));
        assert!(!shows("top: shown=off left=battery"));
    }

    #[test]
    fn shows_clock_and_date_only_for_a_shown_bar_with_that_item() {
        let parse = |s: &str| s.parse::<Config>().expect("parses");
        assert!(parse(DEFAULT).shows_clock());
        assert!(!parse(DEFAULT).shows_date());
        assert!(parse("bottom: center=date").shows_date());
        assert!(!parse("bottom: center=date").shows_clock());
        assert!(!parse("top: shown=off right=clock,date").shows_clock());
        assert!(!parse("top: shown=off right=clock,date").shows_date());
        assert!(!parse("top: left=book_title right=battery").shows_clock());
    }

    #[test]
    fn neighbouring_text_is_one_piece() {
        let config: Config = "top: left=page,book_percent".parse().expect("parses");
        let left = config.render(&state()).top.expect("shown").left;
        assert_eq!(left.0, [Piece::Text("1 · 50%".into())]);
    }
}
