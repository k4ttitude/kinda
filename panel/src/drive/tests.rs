//! The drive, region and phases each kind of update gets, as the firmware
//! runs them.

use embedded_graphics::{
    pixelcolor::Gray4,
    prelude::*,
    primitives::Rectangle,
};

use alloc::{boxed::Box, vec};

use super::*;
use crate::image::PairTable;

/// A white image with a `w`×`h` rectangle of UI luma `luma` at (`x`, `y`).
fn with_rect(x: i32, y: i32, w: u32, h: u32, luma: u8) -> Gray {
    let mut image = Gray::new();
    let Ok(()) = image.fill_solid(&Rectangle::new(Point::new(x, y), Size::new(w, h)), Gray4::new(luma));
    image
}

/// A row of glyph edges: one 1 px column of each UI luma, 0 to 15, or with
/// every luma `k` swapped for `15 - k` (the chosen option of a button
/// group).
fn edge_row(inverted: bool) -> Gray {
    let mut image = Gray::new();
    for k in 0..16u8 {
        let luma = if inverted { 15 - k } else { k };
        let Ok(()) = image.fill_solid(&Rectangle::new(Point::new(100 + i32::from(k), 100), Size::new(1, 30)), Gray4::new(luma));
    }
    image
}

/// Drives that have shown one update, so the next isn't the first.
fn after_boot() -> Drives {
    let mut drives = Drives::new();
    drives.shown(Drive::Full);
    drives
}

const TURN: Change = Change::Turn(TurnTable::Standard);
const REDRIVE_TURN: Change = Change::Turn(TurnTable::RedriveBlack);

const NEVER: fn(u32) -> bool = |_| false;

#[test]
fn the_first_update_clears_the_whole_panel_with_gc16() {
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    for change in [Change::Partial, Change::LookupClosed(Close::Page), Change::LookupClosed(Close::Full), Change::Screen, Change::Clean, TURN, REDRIVE_TURN] {
        // Even with nothing changed: the panel's state at boot is unknown.
        for next in [&white, &black] {
            let update = Drives::new().plan(&white, next, change, NEVER);
            assert_eq!(update, Some(Update::whole(Drive::Full)), "{change:?}");
        }
    }
    let update = Update::whole(Drive::Full);
    let (table, skip) = update.drive().waveform();
    assert_eq!(skip, Skip::White);
    // White after the clear: the phases it skips drive no gray from white.
    let phases = update.phases(&white, &black);
    assert_eq!(phases, 18..table.len());
    assert!((0..15).all(|to| (0..phases.start).all(|p| waveform::code_of(table, 15, to, p) == 0)));
}

#[test]
fn the_lock_screen_lightens_old_ink_that_turns_to_paper() {
    let (page, lock) = (with_rect(100, 100, 40, 30, 0), with_rect(300, 300, 40, 30, 0));
    let update = Update::lock_screen();
    let (table, skip) = update.drive().waveform();
    let active = page.active(&lock, update.rows(), update.chunks(), skip);
    #[expect(clippy::large_stack_arrays, reason = "host test: the thread stack holds the table before it moves to the heap")]
    let mut pairs = Box::new(PairTable([0; 65536]));
    let mut frame = vec![[0; crate::ROW_WORDS]; GATE_ROWS];
    let (mut lightened, mut darkened) = (0, 0);
    for phase in &table[update.phases(&page, &lock)] {
        pairs.build(phase, skip);
        page.phase_frame(&lock, &pairs, &active, &mut frame, update.rows());
        let ones = |mask: u32| frame.iter().flatten().map(|w| (w & mask).count_ones()).sum::<u32>();
        lightened += ones(0xAAAA_AAAA);
        darkened += ones(0x5555_5555);
    }
    // 40x30 pixels each: the old black gets 18 lighten phases, the new one
    // 16 darken phases, and the paper around them nothing.
    assert_eq!((lightened, darkened), (1200 * 18, 1200 * 16));
}

#[test]
fn nothing_changed_means_no_update() {
    let image = with_rect(100, 100, 40, 30, 0);
    for change in [Change::Partial, Change::Screen, Change::Clean, TURN, REDRIVE_TURN] {
        assert_eq!(after_boot().plan(&image, &image, change, |_| true), None, "{change:?}");
    }
}

#[test]
fn a_tap_drives_its_region_with_the_tap_table_from_its_first_phase() {
    let drives = after_boot();
    // A row of anti-aliased text inverts: the tap table starts it at 12.
    let (row, inverted) = (edge_row(false), edge_row(true));
    let update = drives.plan(&row, &inverted, Change::Partial, |_| true).expect("the row changed");
    assert_eq!(update.drive(), Drive::Tap);
    let (table, skip) = update.drive().waveform();
    assert!(core::ptr::eq(table, waveform::TAP), "a tap runs `waveform::TAP`");
    assert_eq!(skip, Skip::Nothing);
    // Portrait x 100..116 is gate rows 568..584; y 100..130 chunks 6..9.
    // The region adds 16 rows and one chunk each side.
    assert_eq!(update.rows(), 552..600);
    assert_eq!(update.chunks(), 5..10);
    assert_eq!(update.phases(&row, &inverted), 12..table.len());
    // Text that goes: its gray edges start their erase at 12 too.
    let gone = drives.plan(&row, &Gray::new(), Change::Partial, NEVER).expect("changed");
    assert_eq!(gone.phases(&row, &Gray::new()), 12..table.len());
    // Black on white: white to black starts at 21, black to white at 16.
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    let to_black = drives.plan(&white, &black, Change::Partial, NEVER).expect("changed");
    assert_eq!(to_black.phases(&white, &black), 21..table.len());
    let to_white = drives.plan(&black, &white, Change::Partial, NEVER).expect("changed");
    assert_eq!(to_white.phases(&black, &white), 16..table.len());
}

#[test]
fn page_drives_cover_the_panel_and_scan_one_lead_phase() {
    let drives = after_boot();
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    let turn = drives.plan(&black, &white, TURN, NEVER).expect("changed");
    assert_eq!(turn, Update::whole(Drive::StrongBlack));
    assert!(core::ptr::eq(turn.drive().waveform().0, &waveform::STRONG_BLACK[..]));
    // Black to white starts at 16; one no-op phase before it.
    let phases = turn.phases(&black, &white);
    assert_eq!(phases.start, 16 - PAGE_LEAD_PHASES);
    assert!(phases.end <= waveform::STRONG_BLACK.len());
}

#[test]
fn a_screen_change_drives_aligned_from_its_first_phase() {
    let drives = after_boot();
    // Anti-aliased text changes: the trimmed GC16 would start at phase 0 or
    // 1 and run 35 phases; `ALIGNED` starts at 12, one lead phase before.
    let (row, inverted) = (edge_row(false), edge_row(true));
    let screen = drives.plan(&row, &inverted, Change::Screen, NEVER).expect("the row changed");
    assert_eq!(screen, Update::whole(Drive::Aligned));
    let (table, skip) = screen.drive().waveform();
    assert!(core::ptr::eq(table, &waveform::ALIGNED[..]));
    assert_eq!(skip, Skip::Nothing);
    let phases = screen.phases(&row, &inverted);
    assert_eq!(phases.start, 12 - PAGE_LEAD_PHASES);
    assert!(phases.end <= table.len());
    let trimmed = image::driven_phases(&waveform::GC16_FAST, &row, &inverted, screen.rows(), screen.chunks(), PAGE_LEAD_PHASES);
    assert!(phases.len() < trimmed.len());
    // Anti-aliased text giving way to white: its edges' erase starts at 12.
    let cleared = drives.plan(&row, &Gray::new(), Change::Screen, NEVER).expect("changed");
    assert_eq!(cleared.phases(&row, &Gray::new()).start, 12 - PAGE_LEAD_PHASES);
    // Black to white starts at 16, as for a page turn.
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    let to_white = drives.plan(&black, &white, Change::Screen, NEVER).expect("changed");
    assert_eq!(to_white.phases(&black, &white).start, 16 - PAGE_LEAD_PHASES);
}

#[test]
fn turns_drive_their_table_and_screens_and_taps_keep_aligned() {
    let drives = after_boot();
    // Anti-aliased text, and black alone: the same phases as a new screen.
    let (row, inverted) = (edge_row(false), edge_row(true));
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    let plan = |change, old: &Gray, new: &Gray| drives.plan(old, new, change, NEVER).expect("changed");
    let cases = [(TURN, Drive::StrongBlack, &waveform::STRONG_BLACK), (REDRIVE_TURN, Drive::RedriveBlack, &waveform::REDRIVE_BLACK)];
    for (change, drive, table) in cases {
        for (old, new) in [(&row, &inverted), (&black, &white)] {
            let (turn, screen) = (plan(change, old, new), plan(Change::Screen, old, new));
            assert_eq!((&turn, &screen), (&Update::whole(drive), &Update::whole(Drive::Aligned)));
            assert_eq!(turn.phases(old, new), screen.phases(old, new), "{drive:?}");
            assert_eq!(plan(Change::Partial, old, new).drive(), Drive::Tap);
        }
        let (runs, skip) = drive.waveform();
        assert!(core::ptr::eq(runs, &table[..]), "{drive:?}");
        assert_eq!(skip, Skip::Nothing);
        // It counts toward the next full refresh, as a new screen does.
        assert_eq!(drive.since_full(1), 2);
    }
}

#[test]
fn a_due_full_refresh_takes_screen_changes_and_turns_but_not_taps() {
    let drives = after_boot();
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    for change in [Change::Screen, TURN, REDRIVE_TURN] {
        assert_eq!(drives.plan(&white, &black, change, |_| true), Some(Update::whole(Drive::Gc16)), "{change:?}");
    }
    assert_eq!(drives.plan(&white, &black, Change::Partial, |_| true).map(|u| u.drive()), Some(Drive::Tap));
    assert_eq!(Update::whole(Drive::Gc16).phases(&white, &black), 0..waveform::GC16.len());
}

#[test]
fn leaving_a_book_gets_the_full_refresh_and_the_lock_screen_a_clear_too() {
    let mut drives = after_boot();
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    drives.shown(Drive::StrongBlack);
    // Not due, and still full; the count starts over.
    let clean = drives.plan(&black, &white, Change::Clean, NEVER).expect("changed");
    assert_eq!(clean, Update::whole(Drive::Gc16));
    drives.shown(clean.drive());
    assert_eq!(drives.since_full(), 0);
    assert_eq!(drives.plan(&white, &white, Change::Clean, NEVER), None);
    assert_eq!(Update::lock_screen(), Update::whole(Drive::Full));
}

#[test]
fn screen_changes_count_toward_the_next_full_refresh() {
    // A full GC16 every third screen, as `Display::full_due` with 3.
    let every_3 = |since: u32| since + 1 >= 3;
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    let mut drives = Drives::new();
    let step = |drives: &mut Drives, change, next_black: bool| {
        let (shown, next) = if next_black { (&white, &black) } else { (&black, &white) };
        let drive = drives.plan(shown, next, change, every_3).expect("changed").drive();
        drives.shown(drive);
        (drive, drives.since_full())
    };
    assert_eq!(step(&mut drives, Change::Screen, true), (Drive::Full, 0));
    assert_eq!(step(&mut drives, Change::Screen, false), (Drive::Aligned, 1));
    assert_eq!(step(&mut drives, Change::Partial, true), (Drive::Tap, 1));
    assert_eq!(step(&mut drives, TURN, false), (Drive::StrongBlack, 2));
    assert_eq!(step(&mut drives, TURN, true), (Drive::Gc16, 0));
    assert_eq!(step(&mut drives, Change::Screen, false), (Drive::Aligned, 1));
    assert_eq!(step(&mut drives, Change::Screen, true), (Drive::Aligned, 2));
    assert_eq!(step(&mut drives, Change::Screen, false), (Drive::Gc16, 0));
    // Turns alone, with either table.
    for (change, drive) in [(TURN, Drive::StrongBlack), (REDRIVE_TURN, Drive::RedriveBlack)] {
        for (next_black, shown) in [(true, (drive, 1)), (false, (drive, 2)), (true, (Drive::Gc16, 0))] {
            assert_eq!(step(&mut drives, change, next_black), shown);
        }
    }
}

#[test]
fn only_a_shown_update_ends_the_first_one() {
    let (white, black) = (Gray::new(), with_rect(100, 100, 40, 30, 0));
    let mut drives = Drives::new();
    // The first update failed (the panel didn't power): `shown` isn't
    // called, so the next update clears the panel again.
    let failed = drives.plan(&white, &black, Change::Screen, NEVER).expect("first");
    assert_eq!(failed.drive(), Drive::Full);
    assert_eq!(drives.plan(&black, &white, Change::Partial, NEVER).map(|u| u.drive()), Some(Drive::Full));
    // Once one shows, even a tap, the next follows the UI's change.
    drives.shown(Drive::Tap);
    assert_eq!(drives.plan(&black, &white, Change::Partial, NEVER).map(|u| u.drive()), Some(Drive::Tap));
}

#[test]
fn the_least_drive_time_is_the_phase_floor_per_phase() {
    assert_eq!(min_drive_us(0), 0);
    assert_eq!(min_drive_us(24), 288_000);
    assert_eq!(min_drive_us(usize::MAX), u64::MAX);
}

#[test]
fn closing_the_dictionary_drives_the_whole_page() {
    let drives = after_boot();
    let (shown, next) = (edge_row(false), edge_row(true));
    for (close, drive) in [(Close::Page, Drive::RedriveBlack), (Close::Full, Drive::Gc16)] {
        // Never the periodic full refresh, however many screens passed.
        assert_eq!(drives.plan(&shown, &next, Change::LookupClosed(close), |_| true), Some(Update::whole(drive)), "{close:?}");
    }
    let tap = drives.plan(&shown, &next, Change::Partial, NEVER);
    assert_eq!(drives.plan(&shown, &next, Change::LookupClosed(Close::Region), NEVER), tap);
    assert_eq!(drives.plan(&shown, &shown, Change::LookupClosed(Close::Page), NEVER), None, "nothing changed");
}

/// Darken minus lighten frames that `rounds` lookups on one page leave on a
/// pixel, from the page's gray over the panel's and back. A push in one
/// direction adds up, and no refresh takes it back.
#[test]
fn lookups_on_one_page_leave_little_charge() {
    let net = |drive: Drive, from: u8, to: u8| -> i32 {
        let (table, _) = drive.waveform();
        (0..table.len()).map(|p| match waveform::code_of(table, usize::from(from), usize::from(to), p) { 1 => 1, 2 => -1, _ => 0 }).sum()
    };
    let covered = |page: u8, panel: u8, close| net(Drive::Tap, page, panel) + net(close, panel, page);
    // Text and paper the panel doesn't cover: driven at the close only.
    assert_eq!((net(Drive::RedriveBlack, 0, 0), net(Drive::RedriveBlack, 15, 15)), (2, -2));
    assert!((1..15).all(|gray| net(Drive::RedriveBlack, gray, gray) == 0));
    // Under the panel's paper: nearer to none than with a tap's close.
    assert_eq!((covered(0, 15, Drive::RedriveBlack), covered(0, 15, Drive::Tap)), (-2, -7));
    assert_eq!((covered(15, 15, Drive::RedriveBlack), covered(15, 15, Drive::Tap)), (-4, -4));
    for gray in image::LEVEL {
        assert!(covered(gray, 15, Drive::RedriveBlack).abs() <= covered(gray, 15, Drive::Tap).abs(), "{gray}");
    }
}
