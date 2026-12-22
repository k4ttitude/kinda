use alloc::{format, vec::Vec};

use super::*;
use crate::storage::MemStorage;

const LEFT: SlotId = SlotId { edge: Edge::Top, place: Place::Left };
const CENTER: SlotId = SlotId { edge: Edge::Top, place: Place::Center };

fn config(text: &str) -> Config {
    text.parse().expect("the test's config parses")
}

fn all_slots() -> impl Iterator<Item = SlotId> {
    Edge::ALL.into_iter().flat_map(|edge| Place::ALL.map(|place| SlotId { edge, place }))
}

fn loaded(file: &[u8]) -> Config {
    Config::load(&mut MemStorage::with(&[(PATH, file)])).expect("the card works")
}

#[test]
fn the_default_is_the_engines() {
    assert_eq!(Config::default(), config(DEFAULT));
}

#[test]
fn a_slot_offers_each_item_once_and_the_center_no_progress_bar() {
    let mut c = config("");
    assert_eq!(c.offered(LEFT).count(), 14);
    assert_eq!(c.offered(CENTER).count(), 13);
    assert!(!c.offered(CENTER).any(|i| matches!(i, Item::ProgressBar(_))));
    assert!(c.apply(Edit::Add(LEFT, Item::Clock)));
    assert!(!c.offered(LEFT).any(|i| i == Item::Clock));
    // A progress bar counts as held whatever its style.
    let c = config("top: left=progress_bar(thin/track)");
    assert!(!c.offered(LEFT).any(|i| matches!(i, Item::ProgressBar(_))));
}

#[test]
fn edits_that_change_nothing_say_so() {
    let mut c = config("top: left=clock,date center=page");
    let before = c.clone();
    let bar = Item::ProgressBar(ProgressBarStyle::default());
    for edit in [
        Edit::Shown(Edge::Top, true),
        Edit::TextSize(Edge::Top, TextSize::Medium),
        Edit::Separators(Edge::Bottom, false),
        Edit::Add(LEFT, Item::Clock),
        Edit::Add(CENTER, bar),
        Edit::Remove(LEFT, 2),
        Edit::Remove(LEFT, u8::MAX),
        Edit::Move(LEFT, 0, Toward::Left),
        Edit::Move(LEFT, 1, Toward::Right),
        Edit::Move(LEFT, 2, Toward::Left),
        Edit::Move(LEFT, u8::MAX, Toward::Right),
        Edit::Style(LEFT, 0, ProgressBarStyle::default()),
        Edit::Style(LEFT, 9, ProgressBarStyle::default()),
    ] {
        assert!(!c.apply(edit), "{edit:?}");
        assert_eq!(c, before, "{edit:?}");
    }
}

#[test]
fn a_full_slot_takes_no_more() {
    let mut c = config("");
    while let Some(item) = c.offered(LEFT).last() {
        assert!(c.apply(Edit::Add(LEFT, item)));
    }
    assert_eq!(c.items(LEFT).len(), MAX_SLOT_ITEMS);
    assert!(!c.apply(Edit::Add(LEFT, Item::BookTimeLeft)));
}

/// The largest config the settings can make saves, loads back the same, and
/// stays under the size a load accepts.
#[test]
fn the_fullest_config_saves_and_loads() {
    let mut c = config("");
    for slot in all_slots() {
        // From the end of the list, so side slots hold the longest item.
        while let Some(item) = c.offered(slot).last() {
            assert!(c.apply(Edit::Add(slot, item)));
        }
        if slot.place != Place::Center {
            assert!(c.apply(Edit::Style(slot, 0, ProgressBarStyle::default().with_track(true))));
        }
    }
    for edge in Edge::ALL {
        assert!(c.apply(Edit::Shown(edge, false)));
        assert!(c.apply(Edit::TextSize(edge, TextSize::Large)));
        assert!(c.apply(Edit::Separators(edge, true)));
    }
    let mut card = MemStorage::default();
    c.save(&mut card).expect("saves");
    assert!(card.size(PATH).expect("written") < MAX_FILE_BYTES);
    assert_eq!(Config::load(&mut card), Ok(c));
}

#[test]
fn a_config_with_nothing_in_it_is_not_a_lost_file() {
    let empty = config("");
    let mut card = MemStorage::default();
    empty.save(&mut card).expect("saves");
    assert_eq!(Config::load(&mut card), Ok(empty));
    // A file with no bytes, or none left, is one a damaged card lost.
    for lost in [b"".as_slice(), b" \r\n\n"] {
        assert_eq!(loaded(lost), Config::default());
    }
}

#[test]
fn no_file_gives_the_default() {
    assert_eq!(Config::load(&mut MemStorage::default()), Ok(Config::default()));
}

#[test]
fn a_bad_bar_line_keeps_the_other_bar() {
    let default = Config::default();
    let good = config("top: size=large left=page");
    let c = loaded(b"top: size=large left=page\nbottom: left=item_from_the_future");
    assert_eq!((c.bar(Edge::Top), c.bar(Edge::Bottom)), (good.bar(Edge::Top), default.bar(Edge::Bottom)));
    let c = loaded(b"top: left=\xff\xfe\nbottom: shown=off");
    assert_eq!(c.bar(Edge::Top), default.bar(Edge::Top));
    assert!(!c.bar(Edge::Bottom).shown());
}

#[test]
fn garbage_truncated_and_oversized_files_never_panic() {
    let whole = format!("{FILE_HEADER}\n{}", config("top: size=large separators=on left=clock,progress_bar(thick/track)\nbottom: center=page"));
    for cut in 0..whole.len() {
        // Any answer will do; it must save and load as itself.
        let c = loaded(whole.as_bytes().get(..cut).unwrap_or_default());
        let mut card = MemStorage::default();
        c.save(&mut card).expect("saves");
        assert_eq!(Config::load(&mut card), Ok(c), "cut at {cut}");
    }
    for garbage in [b"{\"a\":1}".as_slice(), b"\x00\xff\x00", b"top\nbottom", b":::", b"top: left=\ntop: left=,"] {
        assert_eq!(loaded(garbage), Config::default());
    }
    let mut big = b"top: left=page\n#".to_vec();
    big.resize(usize::try_from(MAX_FILE_BYTES).expect("small") + 1, b'x');
    assert_eq!(loaded(&big), Config::default());
}

#[test]
fn a_hand_written_slot_is_cut_to_what_the_settings_list() {
    let long = Vec::from_iter(core::iter::repeat_n("clock", MAX_SLOT_ITEMS + 5)).join(",");
    assert_eq!(loaded(format!("top: left={long}").as_bytes()).items(LEFT).len(), MAX_SLOT_ITEMS);
}

#[test]
fn a_merge_keeps_what_changed_and_takes_the_rest() {
    let card = "top: shown=off size=small left=page center=date right=clock\nbottom: size=large separators=on left=page";
    // Each part alone: the merged config is the card's with that one edit.
    for edit in [
        Edit::Shown(Edge::Bottom, false),
        Edit::TextSize(Edge::Top, TextSize::Large),
        Edit::Separators(Edge::Top, true),
        Edit::Remove(LEFT, 0),
        Edit::Remove(SlotId { edge: Edge::Bottom, place: Place::Center }, 0),
        Edit::Add(SlotId { edge: Edge::Bottom, place: Place::Right }, Item::Date),
    ] {
        let mut ours = Config::default();
        let mut changes = Changes::default();
        assert!(changes.is_empty());
        assert!(ours.apply(edit), "{edit:?}");
        changes.note(edit);
        assert!(!changes.is_empty());
        let edited = ours.clone();
        ours.merge(config(card), changes);
        let expected = {
            let mut c = config(card);
            match edit {
                Edit::Shown(edge, v) => c.bar_mut(edge).shown = v,
                Edit::TextSize(edge, v) => c.bar_mut(edge).text_size = v,
                Edit::Separators(edge, v) => c.bar_mut(edge).separators = v,
                Edit::Add(slot, _) | Edit::Remove(slot, _) | Edit::Move(slot, ..) | Edit::Style(slot, ..) => {
                    *c.bar_mut(slot.edge).items_mut(slot.place) = edited.items(slot).to_vec();
                }
            }
            c
        };
        assert_eq!(ours, expected, "{edit:?}");
    }
}
