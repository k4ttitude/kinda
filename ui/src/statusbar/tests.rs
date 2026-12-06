//! What "done" means for exercise 1. Claude's file: these tests define the
//! behavior. They are `#[ignore]`d so the workspace stays green; run them with
//! `cargo test -p kinda-ui statusbar -- --ignored` and remove each `#[ignore]`
//! once its test passes.
//!
//! The config format, one setting per line, in any order:
//!
//! ```text
//! position: both          # top | bottom | both | hidden
//! size: medium            # small | medium | large
//! separators: off         # on | off
//! progress: thin          # off | thin | normal | thick
//! top: left=book_title right=clock
//! bottom: left=chapter_title center=page_in_chapter right=book_percent,battery
//! ```
//!
//! - `#` starts a comment; blank lines and spaces around words don't matter.
//! - A missing setting takes its default: position bottom, size medium,
//!   separators off, progress off, empty slots.
//! - A slot holds one or more items, joined by commas. Unnamed slots are empty.
//! - Printing a config writes the four settings in the order above, then the
//!   `top:` and `bottom:` lines, each only if it has items, slots in the order
//!   left, center, right. `io::DEFAULT` is in that form.

extern crate std;

use alloc::string::ToString;
use std::format;

use super::*;

const ITEMS: [&str; 13] = [
    "clock",
    "date",
    "battery",
    "battery_icon",
    "battery_percent",
    "book_title",
    "chapter_title",
    "page_in_chapter",
    "page",
    "book_percent",
    "chapter_percent",
    "chapter_time_left",
    "book_time_left",
];

fn state() -> ReaderState<'static> {
    ReaderState {
        book_title: "Pride and Prejudice",
        chapter_title: "Chapter 1",
        page_in_chapter: 3,
        pages_in_chapter: 14,
        page: 3,
        book_progress: 0.0149,
        chapter_progress: 0.214,
        minutes_left_in_chapter: Some(12),
        minutes_left_in_book: Some(192),
        battery: Some(Battery { percent: 82, charging: false }),
        time: Some(Time { hour: 14, minute: 32 }),
        date: Some(Date { month: 12, day: 6, weekday: Weekday::Saturday }),
    }
}

fn parse(s: &str) -> Config {
    s.parse().unwrap_or_else(|e| panic!("{s:?} should parse: {e}"))
}

/// What a config with only `item` in the bottom center shows for `state`.
fn show(item: &str, state: &ReaderState<'_>) -> alloc::string::String {
    let config = parse(&format!("bottom: center={item}"));
    let bottom = config.render(state).bottom.expect("bottom bar shows by default");
    bottom.center.to_string()
}

// ---------------------------------------------------------------- items

#[test]
#[ignore = "exercise 1"]
fn every_item_name_parses_and_prints_back() {
    for name in ITEMS {
        let item: Item = name.parse().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(item.to_string(), name);
    }
}

#[test]
#[ignore = "exercise 1"]
fn unknown_item_names_are_errors() {
    for bad in ["", "clok", "Clock", "book title", "clock "] {
        assert!(bad.parse::<Item>().is_err(), "{bad:?} should not parse");
    }
}

#[test]
#[ignore = "exercise 1"]
fn clock_and_date() {
    assert_eq!(show("clock", &state()), "14:32");
    let early = ReaderState { time: Some(Time { hour: 9, minute: 5 }), ..state() };
    assert_eq!(show("clock", &early), "09:05");
    let unset = ReaderState { time: None, date: None, ..state() };
    assert_eq!(show("clock", &unset), "--:--");
    assert_eq!(show("date", &state()), "Sat 6 Dec");
    assert_eq!(show("date", &unset), "--");
}

#[test]
#[ignore = "exercise 1"]
fn battery_items() {
    assert_eq!(show("battery", &state()), "[battery] 82%");
    assert_eq!(show("battery_icon", &state()), "[battery]");
    assert_eq!(show("battery_percent", &state()), "82%");
    let charging = ReaderState { battery: Some(Battery { percent: 64, charging: true }), ..state() };
    assert_eq!(show("battery", &charging), "[charging] 64%");
    // The icon is a piece of its own, so it can be drawn as an icon.
    let config = parse("bottom: right=battery_icon");
    let right = config.render(&state()).bottom.unwrap().right;
    assert_eq!(right.0, [Piece::BatteryIcon { percent: 82, charging: false }]);
    // An unreadable battery shows nothing at all.
    let unknown = ReaderState { battery: None, ..state() };
    assert_eq!(show("battery", &unknown), "");
}

#[test]
#[ignore = "exercise 1"]
fn titles_and_pages() {
    assert_eq!(show("book_title", &state()), "Pride and Prejudice");
    assert_eq!(show("chapter_title", &state()), "Chapter 1");
    assert_eq!(show("page_in_chapter", &state()), "3/14");
    assert_eq!(show("page", &ReaderState { page: 143, ..state() }), "143");
}

#[test]
#[ignore = "exercise 1"]
fn percents_round_down() {
    assert_eq!(show("book_percent", &state()), "1%");
    assert_eq!(show("chapter_percent", &state()), "21%");
    // 99.9% read is not finished.
    assert_eq!(show("book_percent", &ReaderState { book_progress: 0.999, ..state() }), "99%");
    assert_eq!(show("book_percent", &ReaderState { book_progress: 1.0, ..state() }), "100%");
    assert_eq!(show("book_percent", &ReaderState { book_progress: 0.0, ..state() }), "0%");
}

#[test]
#[ignore = "exercise 1"]
fn time_left() {
    assert_eq!(show("chapter_time_left", &state()), "12 min");
    assert_eq!(show("book_time_left", &state()), "3 h 12 min");
    let s = |m| ReaderState { minutes_left_in_book: m, ..state() };
    assert_eq!(show("book_time_left", &s(Some(120))), "2 h");
    assert_eq!(show("book_time_left", &s(Some(0))), "0 min");
    assert_eq!(show("book_time_left", &s(None)), "--");
}

#[test]
#[ignore = "exercise 1"]
fn items_in_one_slot_are_joined_with_a_dot() {
    let config = parse("bottom: right=book_percent,battery");
    assert_eq!(config.render(&state()).bottom.unwrap().right.to_string(), "1% · [battery] 82%");
    // An item that shows nothing doesn't leave a stray dot.
    let unknown = ReaderState { battery: None, ..state() };
    assert_eq!(config.render(&unknown).bottom.unwrap().right.to_string(), "1%");
}

// ---------------------------------------------------------------- config

#[test]
#[ignore = "exercise 1"]
fn the_default_config_renders_like_the_design() {
    let r = parse(DEFAULT).render(&state());
    let top = r.top.expect("top bar");
    let bottom = r.bottom.expect("bottom bar");
    assert_eq!([top.left.to_string(), top.center.to_string(), top.right.to_string()], ["Pride and Prejudice", "", "14:32"]);
    assert_eq!(
        [bottom.left.to_string(), bottom.center.to_string(), bottom.right.to_string()],
        ["Chapter 1", "3/14", "1% · [battery] 82%"]
    );
    assert_eq!(r.text_size, TextSize::Medium);
    assert!(!r.separators);
    assert_eq!(r.progress, Some(ProgressBar { fraction: 0.0149, thickness: Thickness::Thin }));
}

#[test]
#[ignore = "exercise 1"]
fn the_default_config_prints_back_exactly() {
    assert_eq!(parse(DEFAULT).to_string(), DEFAULT);
}

#[test]
#[ignore = "exercise 1"]
fn any_config_survives_print_and_parse() {
    for s in [
        "",
        "position: hidden",
        "size: large\nseparators: on\nprogress: thick\ntop: center=date",
        "position: top\ntop: left=clock,date,battery_icon right=page",
    ] {
        let config = parse(s);
        assert_eq!(parse(&config.to_string()), config, "{s:?}");
    }
}

#[test]
#[ignore = "exercise 1"]
fn missing_settings_take_their_defaults() {
    let r = parse("").render(&state());
    assert_eq!(r.top, None);
    assert_eq!(r.bottom, Some(Bar::default()));
    assert_eq!(r.text_size, TextSize::Medium);
    assert!(!r.separators);
    assert_eq!(r.progress, None);
    assert_eq!(parse("").to_string(), "position: bottom\nsize: medium\nseparators: off\nprogress: off\n");
}

#[test]
#[ignore = "exercise 1"]
fn order_comments_and_spacing_dont_matter() {
    let tidy = parse("position: both\nsize: small\ntop: left=clock");
    let messy = parse("\n  # my status bar\ntop:   left=clock   # the time\n\nsize:small\n   position: both  \n");
    assert_eq!(messy, tidy);
}

#[test]
#[ignore = "exercise 1"]
fn position_picks_the_bars() {
    let config = |p: &str| parse(&format!("position: {p}\nprogress: normal\ntop: left=clock\nbottom: left=page"));
    let r = config("top").render(&state());
    assert!(r.top.is_some() && r.bottom.is_none());
    assert_eq!(r.progress.map(|p| p.thickness), Some(Thickness::Normal));
    let r = config("bottom").render(&state());
    assert!(r.top.is_none() && r.bottom.is_some());
    let r = config("both").render(&state());
    assert!(r.top.is_some() && r.bottom.is_some());
    let r = config("hidden").render(&state());
    assert!(r.top.is_none() && r.bottom.is_none());
    assert_eq!(r.progress, None, "a hidden status bar has no progress line");
}

#[test]
#[ignore = "exercise 1"]
fn sizes_separators_and_progress_pass_through() {
    let r = parse("size: small\nseparators: on\nprogress: thick").render(&state());
    assert_eq!(r.text_size, TextSize::Small);
    assert!(r.separators);
    assert_eq!(r.progress, Some(ProgressBar { fraction: 0.0149, thickness: Thickness::Thick }));
    assert_eq!(parse("size: large").render(&state()).text_size, TextSize::Large);
}

#[test]
#[ignore = "exercise 1"]
fn errors_say_what_and_where() {
    // (config, the line number and the word the error message must name)
    let cases = [
        ("position: both\nsize: huge", "line 2", "huge"),
        ("colour: red", "line 1", "colour"),
        ("top: left=clok", "line 1", "clok"),
        ("\n\nbottom: middle=clock", "line 3", "middle"),
        ("position: top\nposition: bottom", "line 2", "position"),
        ("top: left=clock left=date", "line 1", "left"),
        ("top: left=", "line 1", "left"),
        ("progress thin", "line 1", "progress thin"),
    ];
    for (config, line, word) in cases {
        let err = config.parse::<Config>().expect_err(config);
        let msg = err.to_string();
        assert!(msg.contains(line) && msg.contains(word), "{config:?} gave {msg:?}");
    }
}
