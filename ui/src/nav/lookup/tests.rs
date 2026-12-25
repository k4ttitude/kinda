//! Holding words, what the panel shows, and that the page under it stays
//! as it was.

use alloc::{format, vec};

use embedded_graphics::primitives::Rectangle;

use super::{super::tests::*, *};
use crate::{
    Event, Key,
    controls::{Area, Command, Controls, Slot},
    dict::tests::ENGLISH,
    nav::{Action, Drive, Overlay},
    storage::MemStorage,
};

type Ui = super::super::Ui<MemStorage>;

const TEXT: &str = "It is a truth universally acknowledged, that Mr. Bennet replied of some one or other of their well-known daughters. ";

/// A book of `TEXT`, open and drawn on `Pixels`, with `files` on the card.
fn open(files: &[(&str, &[u8])]) -> (Ui, Pixels) {
    let text = format!("{}\n\n", TEXT.repeat(3)).repeat(30);
    let mut storage = MemStorage::with(files);
    storage.files.insert("/b.txt".into(), text.into_bytes());
    let mut ui = Ui::new(storage);
    ui.open_book("/b.txt");
    let mut frame = Pixels::new();
    draw(&mut ui, &mut frame);
    (ui, frame)
}

fn draw(ui: &mut Ui, frame: &mut Pixels) -> Option<Refresh> {
    let Ok(refresh) = ui.render(frame);
    refresh
}

/// Holds the `n`th `word` on the page.
fn hold(ui: &mut Ui, word: &str, n: usize) -> Rectangle {
    let reader = ui.reader().unwrap();
    let found = (0..1216).step_by(8).flat_map(|y| (0..684).step_by(8).map(move |x| Point::new(x, y)));
    let mut seen: Vec<Range<u32>> = Vec::new();
    for p in found {
        if let Some(h) = reader.word_at(p)
            && reader.text(&h.part) == word
            && !seen.contains(&h.part)
        {
            seen.push(h.part.clone());
            if seen.len() == n + 1 {
                let area = reader.marks(&h.part).boxes[0];
                ui.handle(Event::LongPress(area.center()));
                return area;
            }
        }
    }
    panic!("no {word} number {n} on the page");
}

fn number(ui: &Ui) -> Option<u16> {
    if let Screen::Lookup { number, .. } = ui.screen() { Some(number) } else { None }
}

fn page(ui: &Ui) -> u16 {
    let Screen::Lookup { page, .. } = ui.screen() else { panic!("{:?}", ui.screen()) };
    page
}

/// Taps the middle of where `action` is.
fn tap_on(ui: &mut Ui, action: Action) {
    let points = (0..1216).step_by(8).flat_map(|y| (0..684).step_by(8).map(move |x| Point::new(x, y)));
    let hits: Vec<Point> = points.filter(|&p| ui.action_at(p) == Some(action)).collect();
    let p = *hits.get(hits.len() / 2).unwrap_or_else(|| panic!("nothing does {action:?}"));
    ui.handle(Event::Tap(p));
}

/// Draws, and checks that the frame is what a whole draw gives.
fn assert_drawn(ui: &mut Ui, frame: &mut Pixels, refresh: Refresh, step: &str) {
    assert_eq!(draw(ui, frame), Some(refresh), "{step}");
    assert!(frame.0 == full_frame(ui).0, "{step}: the frame differs from a whole draw");
}

#[test]
fn the_mark_and_the_panel_come_and_go_in_one_update() {
    let (mut ui, mut frame) = open(&ENGLISH);
    let page = frame.0.clone();
    let mark = hold(&mut ui, "acknowledged", 0);
    let lookup = ui.lookup().unwrap();
    assert_eq!((lookup.title.as_str(), lookup.above), ("acknowledge", false));
    assert!(matches!(&lookup.body, Body::Entry { pages, .. } if pages.len() == 1));
    let panel = lookup.rows.clone();
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "opens");
    // Outside the panel and the mark the page is as it was, and the mark is
    // the page inverted.
    let changed = |y: i32| (0..684).filter(|&x| frame.0[(y * 684 + x) as usize] != page[(y * 684 + x) as usize]).count();
    for y in 0..panel.start {
        assert_eq!(changed(y) > 0, mark.rows().contains(&y), "row {y}");
    }
    let c = mark.center();
    let at = (c.y * 684 + c.x) as usize;
    assert_eq!(frame.0[at], 15 - page[at]);
    // Another word: the mark moves and the panel changes, in one update.
    let first = number(&ui);
    hold(&mut ui, "other", 1);
    assert_ne!(number(&ui), first, "a tap meant for the first panel is dropped");
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "another word");
    // A tap on the page closes both.
    ui.handle(Event::Tap(Point::new(342, 30)));
    assert_eq!(ui.screen(), Screen::Reader);
    assert!(ui.lookup().is_none());
    assert_eq!(draw(&mut ui, &mut frame), Some(Refresh::LookupClosed));
    assert!(frame.0 == page, "the page is back, pixel for pixel");
}

#[test]
fn two_words_of_one_line_swap_their_marks() {
    let (mut ui, mut frame) = open(&ENGLISH);
    for (word, step) in [("truth", "first"), ("universally", "second"), ("truth", "back")] {
        hold(&mut ui, word, 0);
        assert_drawn(&mut ui, &mut frame, Refresh::Partial, step);
    }
}

#[test]
fn every_place_on_the_page_works_and_the_word_stays_visible() {
    let (mut ui, mut frame) = open(&ENGLISH);
    let page = frame.0.clone();
    let mut sides = [0; 2];
    for y in (60..1160).step_by(48) {
        for x in [60, 342, 620] {
            ui.handle(Event::LongPress(Point::new(x, y)));
            let Some(lookup) = ui.lookup() else { continue };
            sides[usize::from(lookup.above)] += 1;
            let rows = lookup.rows.clone();
            for b in &lookup.marks.boxes {
                assert!(b.rows().end <= rows.start || b.rows().start >= rows.end, "the panel covers the word at {x}, {y}");
            }
            assert!(rows.start == 0 || rows.end == 1216);
            assert_drawn(&mut ui, &mut frame, Refresh::Partial, "opens");
            ui.act(Action::CloseLookup);
            draw(&mut ui, &mut frame);
            assert!(frame.0 == page, "{x}, {y}");
        }
    }
    assert!(sides[0] > 10 && sides[1] > 10, "{sides:?}");
}

#[test]
fn a_long_entry_has_pages_and_the_panel_keeps_its_height() {
    let long = format!("<ol>{}</ol>", "<li>To say something at length, and then to say it all once more.</li>".repeat(30));
    let mut idx = b"other\0\0\0\0\0".to_vec();
    idx.extend_from_slice(&u32::try_from(long.len()).unwrap().to_be_bytes());
    let files: [(&str, &[u8]); 3] =
        [("/dictionaries/Long/l.ifo", b"sametypesequence=h\n"), ("/dictionaries/Long/l.idx", &idx), ("/dictionaries/Long/l.dict", long.as_bytes())];
    let (mut ui, mut frame) = open(&files);
    let place = ui.reader().unwrap().position();
    hold(&mut ui, "other", 1);
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "opens");
    let (rows, pages) = (ui.lookup().unwrap().rows.clone(), ui.lookup_pages());
    assert!(pages > 2, "{pages}");
    let last = u16::try_from(pages - 1).unwrap();
    ui.handle(Event::Key(Key::Prev));
    assert_eq!((page(&ui), draw(&mut ui, &mut frame)), (0, None), "nothing before the first");
    tap_on(&mut ui, Action::NextPage);
    assert_eq!(page(&ui), 1);
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "page 2");
    for _ in 0..pages {
        ui.handle(Event::Key(Key::Next));
        draw(&mut ui, &mut frame);
    }
    assert_eq!(page(&ui), last);
    ui.handle(Event::Key(Key::Prev));
    assert_eq!(page(&ui), last - 1);
    assert_eq!((ui.lookup().unwrap().rows.clone(), ui.reader().unwrap().position()), (rows, place), "the book didn't turn");
}

#[test]
fn the_page_and_controls_keep_their_holds() {
    let (mut ui, _) = open(&ENGLISH);
    let hold_next = Slot::ALL.into_iter().fold(Controls::default(), |c, slot| if matches!(slot, Slot::Hold(Area::Left | Area::Middle | Area::Right)) { c.with(slot, Command::NextPage) } else { c });
    ui.device.controls = hold_next;
    let at = |ui: &Ui| ui.reader().unwrap().page_in_chapter().0;
    ui.handle(Event::LongPress(Point::new(342, 20)));
    assert_eq!((ui.screen(), at(&ui)), (Screen::Reader, 1), "blank space");
    ui.act(Action::PickDictionary(None));
    ui.handle(Event::LongPress(Point::new(342, 600)));
    assert_eq!((ui.screen(), at(&ui)), (Screen::Reader, 2), "a word, with the dictionary off");
}

#[test]
fn similar_words_can_be_tapped() {
    let (mut ui, mut frame) = open(&ENGLISH);
    hold(&mut ui, "Bennet", 0);
    let lookup = ui.lookup().unwrap();
    assert_eq!(lookup.title, "Bennet");
    assert!(matches!(&lookup.body, Body::Similar(words) if words == &["benet", "bonnet"]));
    let marks = lookup.marks.clone();
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "not found");
    tap_on(&mut ui, Action::SimilarWord(1));
    let lookup = ui.lookup().unwrap();
    assert_eq!((lookup.title.as_str(), &lookup.marks), ("bonnet", &marks), "the word on the page stays marked");
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "the similar word");
    tap_on(&mut ui, Action::CloseLookup);
    assert_eq!(ui.screen(), Screen::Reader);
}

#[test]
fn a_word_with_a_hyphen_is_looked_up_whole_first() {
    let (mut ui, _) = open(&ENGLISH);
    hold(&mut ui, "known", 0);
    assert_eq!(ui.lookup().unwrap().title, "well-known");
}

#[test]
fn without_a_dictionary_the_button_opens_the_usb_drive() {
    let (mut ui, mut frame) = open(&[]);
    hold(&mut ui, "truth", 0);
    assert!(matches!(ui.lookup().unwrap().body, Body::NoDictionary));
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "none");
    tap_on(&mut ui, Action::Open(Screen::UsbDrive(Drive::Waiting)));
    assert!(ui.wants_drive() && ui.lookup().is_none());
    ui.act(Action::Back);
    assert_eq!(ui.screen(), Screen::Reader, "back to the page, not to the panel");
}

/// A dictionary too big to be read at once.
pub fn big_dictionary() -> Vec<(&'static str, Vec<u8>)> {
    let mut idx = Vec::new();
    for i in 0..30_000u32 {
        idx.extend_from_slice(format!("a{i:06}\0").as_bytes());
        idx.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 4]);
    }
    idx.extend_from_slice(b"truth\0\0\0\0\0\0\0\0\x04");
    vec![("/dictionaries/Big/b.ifo", b"sametypesequence=m\n".to_vec()), ("/dictionaries/Big/b.idx", idx), ("/dictionaries/Big/b.dict", b"real".to_vec())]
}

fn open_big() -> (Ui, Pixels) {
    let files = big_dictionary();
    open(&files.iter().map(|(p, d)| (*p, d.as_slice())).collect::<Vec<_>>())
}

#[test]
fn the_first_lookup_shows_how_far_it_is_and_then_the_word() {
    let (mut ui, mut frame) = open_big();
    hold(&mut ui, "truth", 0);
    assert!(matches!(ui.lookup().unwrap().body, Body::Building { .. }));
    assert!(!ui.work(), "not before the panel is drawn");
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "building");
    let (mut updates, mut steps) = (0, 0);
    while matches!(ui.lookup().unwrap().body, Body::Building { .. }) {
        assert_eq!(ui.deadline(), Some(ui.clock_ms));
        let now = ui.clock_ms + 400;
        ui.tick(now);
        assert!(ui.work());
        steps += 1;
        if matches!(ui.lookup().unwrap().body, Body::Building { .. }) && ui.dirty.is_some() {
            assert_drawn(&mut ui, &mut frame, Refresh::Partial, "progress");
            updates += 1;
        }
    }
    assert!(updates > 0 && updates < steps, "{updates} updates in {steps} steps");
    assert_eq!(ui.lookup().unwrap().title, "truth");
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "the word");
    // The next lookup, and the next start's, need no reading.
    hold(&mut ui, "truth", 1);
    assert!(matches!(ui.lookup().unwrap().body, Body::Entry { .. }));
    let storage = core::mem::take(&mut ui.storage);
    let mut ui = Ui::new(storage);
    ui.open_book("/b.txt");
    hold(&mut ui, "truth", 0);
    assert!(matches!(ui.lookup().unwrap().body, Body::Entry { .. }));
}

#[test]
fn the_first_lookup_can_be_cancelled_and_moved() {
    let (mut ui, mut frame) = open_big();
    hold(&mut ui, "truth", 0);
    draw(&mut ui, &mut frame);
    assert!(ui.work());
    let percent = |ui: &Ui| {
        let Body::Building { builder, .. } = &ui.lookup().unwrap().body else { panic!("not building") };
        builder.as_ref().unwrap().percent()
    };
    let before = percent(&ui);
    hold(&mut ui, "universally", 0);
    assert_eq!((percent(&ui), ui.lookup().unwrap().title.as_str()), (before, "universally"), "it goes on for the other word");
    draw(&mut ui, &mut frame);
    tap_on(&mut ui, Action::CloseLookup);
    draw(&mut ui, &mut frame);
    assert!(ui.lookup().is_none() && !ui.work());
    assert_eq!(ui.screen(), Screen::Reader);
    // HOME and sleep end it too.
    for end in [Event::Key(Key::Home), Event::KeyHold(Key::Power)] {
        let (mut ui, mut frame) = open_big();
        hold(&mut ui, "truth", 0);
        draw(&mut ui, &mut frame);
        ui.handle(end);
        assert!(!ui.dictionary_work(), "{end:?}");
    }
}

#[test]
fn a_card_that_is_out_says_so() {
    let (mut ui, mut frame) = open(&ENGLISH);
    let card = core::mem::replace(&mut ui.storage, MemStorage::no_card());
    // Before Kinda noticed, and after.
    hold(&mut ui, "truth", 0);
    assert!(matches!(ui.lookup().unwrap().body, Body::CardOut));
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "out");
    ui.act(Action::CloseLookup);
    ui.card_gone();
    hold(&mut ui, "truth", 0);
    assert!(matches!(ui.lookup().unwrap().body, Body::CardOut) && ui.overlay().is_none());
    assert!(ui.card_came(card, crate::nav::Came::Same));
    assert_eq!((ui.screen(), ui.lookup().is_none()), (Screen::Reader, true));
    hold(&mut ui, "truth", 0);
    assert_eq!(ui.lookup().unwrap().title, "truth");
    // While the lists are read.
    let (mut ui, mut frame) = open_big();
    hold(&mut ui, "truth", 0);
    draw(&mut ui, &mut frame);
    ui.storage = MemStorage::no_card();
    assert!(ui.work());
    assert!(matches!(ui.lookup().unwrap().body, Body::CardOut));
}

#[test]
fn a_changed_dictionary_is_read_again_and_a_damaged_one_says_so() {
    let (mut ui, _) = open(&ENGLISH);
    hold(&mut ui, "truth", 0);
    // Another list in its place, while Kinda runs.
    ui.storage.files.insert("/dictionaries/English/english.idx".into(), b"plum\0\0\0\0\0\0\0\0\x01truth\0\0\0\0\0\0\0\0\x05".to_vec());
    ui.storage.files.remove("/dictionaries/English/english.syn");
    hold(&mut ui, "truth", 1);
    assert!(matches!(ui.lookup().unwrap().body, Body::Entry { .. }));
    ui.storage.files.insert("/dictionaries/English/english.idx".into(), vec![b'x'; 5000]);
    ui.act(Action::CloseLookup);
    ui.dictionary.open = None;
    hold(&mut ui, "truth", 0);
    assert!(matches!(ui.lookup().unwrap().body, Body::Failed));
}

#[test]
fn the_choice_is_kept_and_follows_the_card() {
    let other = ENGLISH.map(|(p, d)| (p.replace("English", "Zebra"), d));
    let files: Vec<(&str, &[u8])> = ENGLISH.into_iter().chain(other.iter().map(|(p, d)| (p.as_str(), *d))).collect();
    let (mut ui, _) = open(&files);
    ui.act(Action::Open(Screen::Dictionary { page: 0 }));
    let names: Vec<_> = ui.dictionary.list.iter().map(|d| d.name.as_str()).collect();
    assert_eq!((names, ui.dictionary.chosen()), (vec!["English", "Zebra"], Some(0)), "the first one, until one is picked");
    tap_on(&mut ui, Action::PickDictionary(Some(1)));
    assert_eq!(ui.dictionary.chosen(), Some(1));
    let restart = |ui: &mut Ui| {
        let mut new = Ui::new(core::mem::take(&mut ui.storage));
        new.list_dictionaries();
        new
    };
    let mut ui = restart(&mut ui);
    assert_eq!(ui.dictionary.chosen(), Some(1));
    // Its folder is gone: the first one again.
    ui.storage.files.retain(|p, _| !p.contains("Zebra"));
    let mut ui = restart(&mut ui);
    assert_eq!(ui.dictionary.chosen(), Some(0));
    ui.act(Action::PickDictionary(None));
    let mut ui = restart(&mut ui);
    assert!(ui.dictionary.is_off() && ui.dictionary.chosen().is_none());
    // A choice that couldn't be saved waits.
    ui.storage.fail_writes = true;
    ui.act(Action::PickDictionary(Some(0)));
    ui.storage.fail_writes = false;
    ui.flush();
    assert_eq!(restart(&mut ui).dictionary.chosen(), Some(0));
}

#[test]
fn many_dictionaries_take_pages() {
    let paths: Vec<_> = (0..9).map(|i| format!("/dictionaries/D{i}/d")).collect();
    let files: Vec<(alloc::string::String, &[u8])> = paths.iter().flat_map(|p| [(format!("{p}.idx"), &b""[..]), (format!("{p}.dict"), &b""[..])]).collect();
    let (mut ui, mut frame) = open(&files.iter().map(|(p, d)| (p.as_str(), *d)).collect::<Vec<_>>());
    ui.act(Action::Open(Screen::ReaderDefaults));
    ui.act(Action::Open(Screen::Dictionary { page: 0 }));
    assert_drawn(&mut ui, &mut frame, Refresh::Screen, "page 1");
    tap_on(&mut ui, Action::NextPage);
    assert_eq!(ui.screen(), Screen::Dictionary { page: 1 });
    ui.handle(Event::Key(Key::Next));
    assert_eq!(ui.screen(), Screen::Dictionary { page: 1 }, "the last one");
    tap_on(&mut ui, Action::PickDictionary(Some(8)));
    tap_on(&mut ui, Action::PickDictionary(None));
    assert!(ui.dictionary.is_off());
}

#[test]
fn a_turn_after_a_lookup_can_be_a_full_refresh() {
    let (mut ui, mut frame) = open(&ENGLISH);
    let mut look = |ui: &mut Ui| {
        hold(ui, "truth", 0);
        draw(ui, &mut frame);
        ui.act(Action::CloseLookup);
        draw(ui, &mut frame);
        ui.handle(Event::Key(Key::Next));
        // The page drawn ahead serves both.
        ui.take_prerendered().or_else(|| draw(ui, &mut frame))
    };
    assert_eq!(look(&mut ui), Some(Refresh::Turn));
    ui.set_clean_lookups(true);
    assert_eq!(look(&mut ui), Some(Refresh::Clean));
    ui.handle(Event::Key(Key::Next));
    assert_eq!(draw(&mut ui, &mut frame), Some(Refresh::Turn), "only the first");
}

/// The status bar keeps its time under the panel, and shows the new one with
/// the page, in the same update.
#[test]
fn closing_after_the_minute_turned_redraws_the_clock_too() {
    let (mut ui, mut frame) = open(&ENGLISH);
    ui.status_bar = "top: right=clock".parse().unwrap();
    ui.set_time(Some(crate::stats::Timestamp(0)));
    ui.mark(Refresh::Screen);
    draw(&mut ui, &mut frame);
    let page = frame.0.clone();
    hold(&mut ui, "acknowledged", 0);
    draw(&mut ui, &mut frame);
    ui.tick(ui.clock_ms + 61_000);
    ui.act(Action::CloseLookup);
    assert_drawn(&mut ui, &mut frame, Refresh::LookupClosed, "closed");
    assert!(frame.0 != page, "the time moved on");
    assert_eq!(draw(&mut ui, &mut frame), None, "nothing left for a second update");
}

#[test]
fn the_pull_down_and_the_clock_work_over_the_panel() {
    let (mut ui, mut frame) = open(&ENGLISH);
    hold(&mut ui, "acknowledged", 0);
    draw(&mut ui, &mut frame);
    ui.handle(Event::PullDown);
    assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "pull-down");
    ui.handle(Event::PullUp);
    assert_drawn(&mut ui, &mut frame, Refresh::Partial, "closed");
    assert!(ui.lookup().is_some());
    // Going to another place closes it.
    ui.act(Action::CloseBook);
    assert!(!ui.stack.contains(&Screen::Reader));
    ui.tidy_lookup();
    assert!(ui.lookup().is_none());
}

#[test]
fn the_choice_survives_a_card_that_comes_or_cant_be_read() {
    use crate::nav::Came;
    // Picked before the first card: that card gets it.
    let mut ui = Ui::new(MemStorage::no_card());
    ui.act(Action::PickDictionary(None));
    assert!(ui.card_came(MemStorage::with(&ENGLISH), Came::First));
    assert!(ui.dictionary.is_off() && !ui.dictionary.unsaved, "and it's saved there");
    // Another card gets nothing from the one before.
    ui.storage.fail_writes = true;
    ui.act(Action::Open(Screen::Dictionary { page: 0 }));
    ui.act(Action::PickDictionary(Some(0)));
    assert!(ui.dictionary.unsaved);
    assert!(ui.card_came(MemStorage::with(&ENGLISH), Came::Other));
    assert_eq!(ui.dictionary.choice, Choice::First);
}

#[test]
fn the_settings_list_again_when_the_card_was_out_for_a_moment() {
    let (mut ui, mut frame) = open(&ENGLISH);
    ui.act(Action::Open(Screen::Dictionary { page: 0 }));
    draw(&mut ui, &mut frame);
    let card = core::mem::take(&mut ui.storage);
    assert!(ui.card_came(card, crate::nav::Came::Same));
    assert_eq!((ui.screen(), ui.dictionary.list.len()), (Screen::Dictionary { page: 0 }, 1));
    assert_eq!(draw(&mut ui, &mut frame), Some(Refresh::Screen));
    // Also when the list is under another screen.
    ui.act(Action::Back);
    ui.act(Action::Open(Screen::ReaderDefaults));
    ui.act(Action::Open(Screen::StatusBar { page: 0 }));
    let card = core::mem::take(&mut ui.storage);
    assert!(ui.card_came(card, crate::nav::Came::Same));
    ui.act(Action::Back);
    assert_eq!((ui.screen(), ui.dictionary.list.len()), (Screen::ReaderDefaults, 1));
}
