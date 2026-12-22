//! The width part of a progress bar item: `progress_bar(thin/60%)`. After
//! the thickness come `track` and a width from 50% to 100% in tens, each at
//! most once, in either order. It prints as thickness, track, width, and
//! leaves out 100%.

use alloc::string::ToString;

use super::*;
use crate::statusbar::{Battery, Config, DEFAULT, Item, Piece, ReaderState, Thickness};

fn state() -> ReaderState<'static> {
    ReaderState { battery: Some(Battery { percent: 82, charging: false }), ..crate::placeholder::READER }
}

#[test]
fn a_width_parses_and_prints_back() {
    // (written, printed)
    let cases = [
        ("progress_bar(thin/50%)", "progress_bar(thin/50%)"),
        ("progress_bar(thin/track/60%)", "progress_bar(thin/track/60%)"),
        ("progress_bar(normal/track/70%)", "progress_bar(normal/track/70%)"),
        ("progress_bar(thick/80%)", "progress_bar(thick/80%)"),
        ("progress_bar(thick/90%/track)", "progress_bar(thick/track/90%)"),
        ("progress_bar(thin/100%)", "progress_bar(thin)"),
        ("progress_bar(thin/track/100%)", "progress_bar(thin/track)"),
    ];
    for (written, printed) in cases {
        let item: Item = written.parse().expect(written);
        assert_eq!(item.to_string(), printed);
        assert_eq!(printed.parse::<Item>(), Ok(item));
    }
}

#[test]
fn a_bad_or_repeated_part_is_an_error_that_names_the_item() {
    for bad in [
        "progress_bar(thin/60)",
        "progress_bar(thin/0%)",
        "progress_bar(thin/55%)",
        "progress_bar(thin/110%)",
        "progress_bar(thin/-60%)",
        "progress_bar(thin/060%)",
        "progress_bar(thin/%)",
        "progress_bar(60%)",
        "progress_bar(60%/thin)",
        "progress_bar(thin/60%/)",
        "progress_bar(thin//60%)",
        "progress_bar(thin/60%/60%)",
        "progress_bar(thin/60%/70%)",
        "progress_bar(thin/100%/60%)",
        "progress_bar(thin/track/60%/track)",
        "progress_bar(thin/60%",
        "progress_bar/60%",
    ] {
        let message = format!("top: left={bad}").parse::<Config>().expect_err(bad).to_string();
        // A longer item is quoted cut, at 32 characters.
        let quoted = bad.get(..32).unwrap_or(bad);
        assert!(message.contains("line 1") && message.contains(quoted), "{bad:?} gave {message:?}");
    }
    assert!("top: center=progress_bar(thin/60%)".parse::<Config>().is_err(), "the center takes no bar at any width");
}

#[test]
fn the_longest_item_loads_from_a_config() {
    let text = "top: left=progress_bar(normal/track/100%) right=progress_bar(normal/track/60%)";
    let config: Config = text.parse().expect("parses");
    assert_eq!(config.to_string(), "top: left=progress_bar(normal/track) right=progress_bar(normal/track/60%)\n");
    assert!(!DEFAULT.contains("progress_bar"), "the default config has no bar to narrow");
}

#[test]
fn only_a_narrowed_bar_is_a_capped_piece() {
    let config: Config = "top: left=progress_bar(thin/track/60%) right=progress_bar(thin/track/100%)".parse().expect("parses");
    let top = config.render(&state()).top.expect("shown");
    let (fraction, thickness, track) = (state().book_progress, Thickness::Thin, true);
    assert_eq!(top.left.0, [Piece::CappedProgress { fraction, thickness, track, max_width: MaxWidth::Percent60 }]);
    assert_eq!(top.right.0, [Piece::Progress { fraction, thickness, track }]);
    assert_eq!(top.left.to_string(), "[progress]");
}

#[test]
fn widths_are_shares_rounded_down() {
    assert_eq!(MaxWidth::ALL.map(|w| w.of(201)), [100, 120, 140, 160, 180, 201]);
    assert_eq!(MaxWidth::Percent60.of(0), 0);
}
