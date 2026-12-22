//! What "done" means for exercise 1. Claude's file: these tests define the
//! behavior. Run them with `cargo test -p kinda-ui statusbar`.
//!
//! The config format, one line per bar, in any order:
//!
//! ```text
//! top: left=book_title right=clock
//! bottom: size=small separators=on left=chapter_title right=progress_bar(thin)
//! ```
//!
//! A hidden bar keeps its items: `top: shown=off left=clock`.
//!
//! - `#` starts a comment; blank lines and spaces around words don't matter.
//!   A word has no spaces inside: `size=small`, `left=clock,date`,
//!   `progress_bar(thin/track)`.
//! - `top:` and `bottom:` are the only lines, and each appears at most once.
//!   Any other line is an unknown setting, an error that names its line:
//!   `progress:`, `position:`, `size:` and `separators:` among them.
//! - Both bars always exist. A bar with no line, or an empty line (`top:`),
//!   is the default bar: shown, with empty slots. There is no `position:`
//!   setting: each bar's `shown=` says whether it shows.
//! - Everything else belongs to one bar, as `key=value` words on its `top:`
//!   or `bottom:` line, in any order, each at most once:
//!   - `shown=on|off`: whether the bar shows. A hidden bar keeps its other
//!     settings and items, so they print back.
//!   - `size=small|medium|large`: the bar's text size.
//!   - `separators=on|off`: lines between the bar's filled slots.
//!   - `left=`, `center=`, `right=`: the slot's items.
//! - A missing setting takes its default: each bar shown, size medium,
//!   separators off, empty slots.
//! - A slot holds one or more items, joined by commas. Unnamed slots are empty.
//! - `progress_bar(thin|normal|thick)` is an item like the others, but it
//!   shows the book progress as a bar (`Piece::Progress`) that fills what the
//!   slot's other items leave. Plain `progress_bar` means
//!   `progress_bar(normal)`. It goes in the left or right slot only: in the
//!   center slot it's an error. There is no other progress line: a bar
//!   along the page edge is a bar holding `progress_bar(..)`.
//! - The thickness may be followed by `/track`: `progress_bar(thin/track)`
//!   also draws the unread part, as a gray track (`track: true` in the
//!   piece). Without it there's no track, so a bar at 0% draws nothing.
//!   The parentheses hold exactly `<thickness>` or `<thickness>/track`:
//!   anything else (`thin/`, `thin/trak`, `/track`, `track`,
//!   `thin/track/track`) is an error. `progress_bar/track`, with no
//!   parentheses, is an unknown item.
//! - Next to a progress bar there's no dot: one space separates the bar from
//!   the item beside it (`1% [progress]`, `[progress] 1% · [battery] 82%`).
//!   The space is text, like the `" 82%"` after the battery icon.
//! - Printing a config writes the `top:` line, then the `bottom:` line, each
//!   only when that bar has an item or a setting that isn't the default
//!   (`shown=off` counts). A config with only defaults prints as `""`. On a
//!   bar line the words go in the order shown, size, separators, left,
//!   center, right. `shown=`, `size=` and `separators=` are written only
//!   when not the default, and a slot only when it has items. A progress
//!   bar always prints its thickness, then `/track` if it has one:
//!   `progress_bar(normal)`, `progress_bar(thin/track)`. `io::DEFAULT` is
//!   in that form.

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
    let bottom = config.render(state).bottom.expect("the bottom bar shows by default");
    bottom.center.to_string()
}

// ---------------------------------------------------------------- items

#[test]
fn every_item_name_parses_and_prints_back() {
    for name in ITEMS {
        let item: Item = name.parse().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(item.to_string(), name);
    }
}

#[test]
fn unknown_item_names_are_errors() {
    for bad in ["", "clok", "Clock", "book title", "clock "] {
        assert!(bad.parse::<Item>().is_err(), "{bad:?} should not parse");
    }
}

#[test]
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
fn titles_and_pages() {
    assert_eq!(show("book_title", &state()), "Pride and Prejudice");
    assert_eq!(show("chapter_title", &state()), "Chapter 1");
    assert_eq!(show("page_in_chapter", &state()), "3/14");
    assert_eq!(show("page", &ReaderState { page: 143, ..state() }), "143");
}

#[test]
fn percents_round_down() {
    assert_eq!(show("book_percent", &state()), "1%");
    assert_eq!(show("chapter_percent", &state()), "21%");
    // 99.9% read is not finished.
    assert_eq!(show("book_percent", &ReaderState { book_progress: 0.999, ..state() }), "99%");
    assert_eq!(show("book_percent", &ReaderState { book_progress: 1.0, ..state() }), "100%");
    assert_eq!(show("book_percent", &ReaderState { book_progress: 0.0, ..state() }), "0%");
}

#[test]
fn time_left() {
    assert_eq!(show("chapter_time_left", &state()), "12 min");
    assert_eq!(show("book_time_left", &state()), "3 h 12 min");
    let s = |m| ReaderState { minutes_left_in_book: m, ..state() };
    assert_eq!(show("book_time_left", &s(Some(120))), "2 h");
    assert_eq!(show("book_time_left", &s(Some(0))), "0 min");
    assert_eq!(show("book_time_left", &s(None)), "--");
}

#[test]
fn items_in_one_slot_are_joined_with_a_dot() {
    let config = parse("bottom: right=book_percent,battery");
    assert_eq!(config.render(&state()).bottom.unwrap().right.to_string(), "1% · [battery] 82%");
    // An item that shows nothing doesn't leave a stray dot.
    let unknown = ReaderState { battery: None, ..state() };
    assert_eq!(config.render(&unknown).bottom.unwrap().right.to_string(), "1%");
}

// ---------------------------------------------------------------- progress_bar

#[test]
fn progress_bar_parses_and_prints_back() {
    // (written, printed): the thickness is always printed.
    let cases = [
        ("progress_bar(thin)", "progress_bar(thin)"),
        ("progress_bar(normal)", "progress_bar(normal)"),
        ("progress_bar(thick)", "progress_bar(thick)"),
        ("progress_bar", "progress_bar(normal)"),
    ];
    for (written, printed) in cases {
        let item: Item = written.parse().unwrap_or_else(|e| panic!("{written}: {e}"));
        assert_eq!(item.to_string(), printed);
    }
    assert_eq!("progress_bar".parse::<Item>().ok(), "progress_bar(normal)".parse::<Item>().ok());
}

#[test]
fn progress_bar_with_a_track_parses_and_prints_back() {
    // (written, printed): `/track` follows the thickness, and only then.
    let cases = [
        ("progress_bar(thin/track)", "progress_bar(thin/track)"),
        ("progress_bar(normal/track)", "progress_bar(normal/track)"),
        ("progress_bar(thick/track)", "progress_bar(thick/track)"),
        ("progress_bar(thin)", "progress_bar(thin)"),
        ("progress_bar(normal)", "progress_bar(normal)"),
        ("progress_bar(thick)", "progress_bar(thick)"),
        ("progress_bar", "progress_bar(normal)"),
    ];
    for (written, printed) in cases {
        let item: Item = written.parse().unwrap_or_else(|e| panic!("{written}: {e}"));
        assert_eq!(item.to_string(), printed);
    }
    // A track makes a different item; plain `progress_bar` has none.
    for thickness in ["thin", "normal", "thick"] {
        let plain = format!("progress_bar({thickness})").parse::<Item>().ok();
        let tracked = format!("progress_bar({thickness}/track)").parse::<Item>().ok();
        assert!(plain.is_some() && tracked.is_some() && plain != tracked, "{thickness}");
    }
    assert_eq!("progress_bar".parse::<Item>().ok(), "progress_bar(normal)".parse::<Item>().ok());
}

#[test]
fn bad_progress_bar_thicknesses_are_errors() {
    for bad in [
        "progress_bar(huge)",
        "progress_bar(thin",
        "progress_bar()",
        "progress_bar(Thin)",
        "progress_bar(medium)",
        "progress_bar(off)",
        // The argument is exactly `<thickness>` or `<thickness>/track`.
        "progress_bar(thin/)",
        "progress_bar(thin/trak)",
        "progress_bar(/track)",
        "progress_bar(track)",
        "progress_bar(thin/track/track)",
        "progress_bar(thin/Track)",
        "progress_bar(thin track)",
        // A track needs the parentheses and a thickness.
        "progress_bar/track",
    ] {
        assert!(bad.parse::<Item>().is_err(), "{bad:?} should not parse");
    }
    // (config, the line number and the word the error message must name)
    let cases = [
        ("bottom: left=progress_bar(huge)", "line 1", "huge"),
        ("bottom: left=clock\ntop: right=progress_bar(thin", "line 2", "progress_bar(thin"),
        ("bottom: left=clock,progress_bar()", "line 1", "progress_bar()"),
        ("top: right=progress_bar(thin/)", "line 1", "progress_bar(thin/)"),
        ("top: left=clock\nbottom: right=progress_bar(thin/trak)", "line 2", "trak"),
        ("bottom: left=progress_bar(/track)", "line 1", "progress_bar(/track)"),
        ("\ntop: right=page,progress_bar(track)", "line 2", "progress_bar(track)"),
        ("bottom: left=progress_bar(thin/track/track)", "line 1", "progress_bar(thin/track/track)"),
        ("top: left=clock\nbottom: right=progress_bar/track", "line 2", "progress_bar/track"),
    ];
    for (config, line, word) in cases {
        let msg = config.parse::<Config>().expect_err(config).to_string();
        assert!(msg.contains(line) && msg.contains(word), "{config:?} gave {msg:?}");
    }
}

#[test]
fn progress_bar_is_a_piece_with_the_book_progress() {
    let config = parse("top: right=progress_bar(thick)\nbottom: left=progress_bar");
    let r = config.render(&state());
    let piece = |fraction, thickness, track| Piece::Progress { fraction, thickness, track };
    assert_eq!(r.top.unwrap().right.0, [piece(0.0149, Thickness::Thick, false)]);
    assert_eq!(r.bottom.unwrap().left.0, [piece(0.0149, Thickness::Normal, false)]);
    // It follows the book, not the chapter.
    let done = ReaderState { book_progress: 1.0, ..state() };
    let left = config.render(&done).bottom.unwrap().left;
    assert_eq!(left.0, [piece(1.0, Thickness::Normal, false)]);
    let thin = parse("bottom: right=progress_bar(thin)").render(&state()).bottom.unwrap().right;
    assert_eq!(thin.0, [piece(0.0149, Thickness::Thin, false)]);
    // `/track` turns the track on for that item only.
    let r = parse("bottom: left=progress_bar(thick/track) right=progress_bar(thick)").render(&state());
    let bottom = r.bottom.expect("bottom bar");
    assert_eq!(bottom.left.0, [piece(0.0149, Thickness::Thick, true)]);
    assert_eq!(bottom.right.0, [piece(0.0149, Thickness::Thick, false)]);
    // It prints like the bar without one.
    assert_eq!(bottom.left.to_string(), "[progress]");
}

#[test]
fn progress_bar_is_spaced_not_dotted() {
    let config = parse("bottom: left=book_percent,progress_bar right=progress_bar,book_percent,battery");
    let bottom = config.render(&state()).bottom.unwrap();
    assert_eq!(bottom.left.to_string(), "1% [progress]");
    assert_eq!(bottom.right.to_string(), "[progress] 1% · [battery] 82%");
    // An item that shows nothing leaves no stray space next to the bar.
    let config = parse("bottom: right=progress_bar,battery");
    let unknown = ReaderState { battery: None, ..state() };
    assert_eq!(config.render(&unknown).bottom.unwrap().right.to_string(), "[progress]");
}

#[test]
fn progress_bar_in_the_center_is_an_error() {
    // (config, the line number the error message must name)
    let cases = [
        ("bottom: center=progress_bar", "line 1"),
        ("bottom: right=clock\ntop: left=clock center=date,progress_bar(thin)", "line 2"),
    ];
    for (config, line) in cases {
        let msg = config.parse::<Config>().expect_err(config).to_string();
        assert!(msg.contains(line) && msg.contains("progress_bar"), "{config:?} gave {msg:?}");
    }
}

#[test]
fn configs_with_a_progress_bar_survive_print_and_parse() {
    for s in [
        "bottom: left=progress_bar",
        "top: left=progress_bar(thick),clock right=book_percent,progress_bar(thin)\nbottom: left=page",
        "top: left=progress_bar(thin/track)\nbottom: right=clock,progress_bar(thick/track)",
    ] {
        let config = parse(s);
        assert_eq!(parse(&config.to_string()), config, "{s:?}");
    }
    assert_eq!(
        parse("bottom: left=progress_bar right=progress_bar(thin)").to_string(),
        "bottom: left=progress_bar(normal) right=progress_bar(thin)\n"
    );
    assert_eq!(
        parse("top: right=progress_bar(normal/track),battery").to_string(),
        "top: right=progress_bar(normal/track),battery\n"
    );
}

// ---------------------------------------------------------------- config

#[test]
fn the_default_config_renders_like_the_design() {
    let r = parse(DEFAULT).render(&state());
    let top = r.top.expect("top bar");
    let bottom = r.bottom.expect("bottom bar");
    assert_eq!([top.left.to_string(), top.center.to_string(), top.right.to_string()], ["Pride and Prejudice", "", "14:32"]);
    assert_eq!(
        [bottom.left.to_string(), bottom.center.to_string(), bottom.right.to_string()],
        ["Chapter 1", "3/14", "1% · [battery] 82%"]
    );
    for bar in [&top, &bottom] {
        assert_eq!(bar.text_size, TextSize::Medium);
        assert!(!bar.separators);
    }
}

#[test]
fn the_default_config_prints_back_exactly() {
    assert_eq!(parse(DEFAULT).to_string(), DEFAULT);
}

#[test]
fn any_config_survives_print_and_parse() {
    for s in [
        "",
        "top: shown=off",
        "top: shown=off\nbottom: shown=off",
        "bottom: shown=off right=clock size=large",
        "bottom: left=clock\ntop: size=large separators=on center=date",
        "top: left=clock,date,battery_icon right=page",
        "top: separators=on\nbottom: right=clock size=small",
    ] {
        let config = parse(s);
        assert_eq!(parse(&config.to_string()), config, "{s:?}");
    }
}

#[test]
fn missing_settings_take_their_defaults() {
    // No lines: two shown, empty bars.
    let r = parse("").render(&state());
    assert_eq!(r, Rendered { top: Some(Bar::default()), bottom: Some(Bar::default()) });
    let bottom = r.bottom.expect("the bottom bar shows by default");
    assert_eq!(bottom.text_size, TextSize::Medium);
    assert!(!bottom.separators);
    // Default bars don't print, so nothing does.
    assert_eq!(parse("").to_string(), "");
    // A bar line that names only defaults prints nothing.
    for s in ["top:", "top: shown=on size=medium separators=off"] {
        let config = parse(s);
        assert_eq!(config, parse(""), "{s:?}");
        assert_eq!(config.to_string(), "", "{s:?}");
    }
}

#[test]
fn order_comments_and_spacing_dont_matter() {
    let tidy = parse("top: size=small left=clock\nbottom: right=page");
    let messy = parse("\n  # my status bar\n   bottom:  right=page  \n\ntop:   left=clock  size=small # the time\n");
    assert_eq!(messy, tidy);
}

#[test]
fn shown_picks_the_bars() {
    let config = |top: &str, bottom: &str| {
        parse(&format!("top: shown={top} left=clock\nbottom: shown={bottom} left=page"))
    };
    let r = config("on", "off").render(&state());
    assert!(r.top.is_some() && r.bottom.is_none());
    let r = config("off", "on").render(&state());
    assert!(r.top.is_none() && r.bottom.is_some());
    let r = config("on", "on").render(&state());
    assert!(r.top.is_some() && r.bottom.is_some());
    let r = config("off", "off").render(&state());
    assert!(r.top.is_none() && r.bottom.is_none());
    // A bar with no line shows; `shown=off` alone hides it.
    let r = parse("bottom: shown=off").render(&state());
    assert_eq!(r.top, Some(Bar::default()));
    assert_eq!(r.bottom, None);
}

#[test]
fn a_hidden_bar_keeps_its_items() {
    // `shown=off` goes first, then the bar's other settings and slots.
    let s = "top: shown=off size=small separators=on left=clock right=progress_bar(thin)\n";
    let config = parse(s);
    assert_eq!(config.to_string(), s);
    assert_eq!(config.render(&state()).top, None);
    // Written in another order, it prints the same.
    let messy = parse("top: left=clock separators=on right=progress_bar(thin) shown=off size=small");
    assert_eq!(messy, config);
    assert_eq!(messy.to_string(), s);
    // Showing it again brings the items back: the printed config, less its
    // `shown=off`, renders them.
    let shown = parse(&config.to_string().replace("shown=off ", ""));
    let top = shown.render(&state()).top.expect("top bar");
    assert_eq!((top.text_size, top.separators), (TextSize::Small, true));
    assert_eq!(top.left.to_string(), "14:32");
    assert_eq!(top.right.to_string(), "[progress]");
    // A hidden bar with nothing else on its line still prints.
    assert_eq!(parse("bottom: shown=off").to_string(), "bottom: shown=off\n");
}

#[test]
fn sizes_and_separators_pass_through() {
    let r = parse("bottom: size=small separators=on").render(&state());
    let bottom = r.bottom.expect("bottom bar");
    assert_eq!(bottom.text_size, TextSize::Small);
    assert!(bottom.separators);
    let large = parse("bottom: size=large separators=off").render(&state()).bottom.expect("bottom bar");
    assert_eq!(large.text_size, TextSize::Large);
    assert!(!large.separators);
}

#[test]
fn each_bar_has_its_own_size_and_separators() {
    let config = parse("top: size=small separators=on left=clock\nbottom: right=page size=large");
    let r = config.render(&state());
    let top = r.top.expect("top bar");
    let bottom = r.bottom.expect("bottom bar");
    assert_eq!((top.text_size, top.separators), (TextSize::Small, true));
    assert_eq!((bottom.text_size, bottom.separators), (TextSize::Large, false));
    assert_eq!(top.left.to_string(), "14:32");
    assert_eq!(bottom.right.to_string(), "3");
    // Settings before slots, in the order size, separators; defaults left out.
    assert_eq!(
        config.to_string(),
        "top: size=small separators=on left=clock\nbottom: size=large right=page\n"
    );
}

#[test]
fn a_bar_with_only_settings_prints_back() {
    let s = "top: separators=on\nbottom: size=small\n";
    let config = parse(s);
    assert_eq!(config.to_string(), s);
    let r = config.render(&state());
    let top = r.top.expect("top bar");
    assert_eq!(top, Bar { separators: true, ..Bar::default() });
    assert_eq!(r.bottom, Some(Bar { text_size: TextSize::Small, ..Bar::default() }));
}

#[test]
fn errors_say_what_and_where() {
    // (config, the line number and the word the error message must name)
    let cases = [
        ("top: left=clock\nbottom: size=huge", "line 2", "huge"),
        ("top: separators=maybe", "line 1", "maybe"),
        ("top: shown=maybe", "line 1", "maybe"),
        ("top: left=clock\nbottom: shown=off left=clock shown=on", "line 2", "shown"),
        ("top: size=small left=clock size=large", "line 1", "size"),
        ("bottom: separators=on separators=off", "line 1", "separators"),
        ("top: size=", "line 1", "size"),
        ("top: clock", "line 1", "clock"),
        // Size and separators belong to a bar, not to a line of their own.
        ("top: left=clock\nsize: small", "line 2", "size"),
        ("separators: on", "line 1", "separators"),
        ("colour: red", "line 1", "colour"),
        ("top: left=clok", "line 1", "clok"),
        ("\n\nbottom: middle=clock", "line 3", "middle"),
        // `shown=` picks the bars; there is no `position:` setting.
        ("position: both", "line 1", "position"),
        ("top: left=clock\nposition: top", "line 2", "position"),
        // There is no edge line: `progress:` is an unknown setting too.
        ("progress: thin", "line 1", "progress"),
        ("bottom: left=page\n\nprogress: off", "line 3", "progress"),
        // Each line at most once.
        ("top: left=clock\ntop: right=date", "line 2", "top"),
        ("bottom:\ntop: left=clock\nbottom: size=small", "line 3", "bottom"),
        ("top: left=clock left=date", "line 1", "left"),
        ("top: left=", "line 1", "left"),
        // A line with no colon.
        ("top left=clock", "line 1", "top left=clock"),
    ];
    for (config, line, word) in cases {
        let err = config.parse::<Config>().expect_err(config);
        let msg = err.to_string();
        assert!(msg.contains(line) && msg.contains(word), "{config:?} gave {msg:?}");
    }
}
