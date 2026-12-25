extern crate alloc;

use alloc::vec::Vec;

use super::*;
use crate::drive::TurnTable;

const TURN: Change = Change::Turn(TurnTable::Standard);

/// A try every `step_ms` against a chip that answers from `answers_ms` on:
/// when it got an answer, or gave up.
fn wake(from_ms: u64, step_ms: u64, answers_ms: u64) -> Result<u64, u64> {
    let mut wake = Wake::default();
    let mut now = from_ms;
    loop {
        if now >= answers_ms {
            return Ok(now);
        }
        if !wake.again(Fault::NoAnswer, now) {
            return Err(now);
        }
        now += step_ms;
    }
}

#[test]
fn a_chip_that_falls_asleep_is_asked_until_it_answers() {
    // The device's worst case: first asked at 224 ms, awake at 235 ms.
    assert_eq!(wake(224, 4, 235), Ok(236));
    assert_eq!(wake(224, 4, 224), Ok(224), "no wait when it answers at once");
}

#[test]
fn a_dead_chip_is_given_up() {
    assert_eq!(wake(224, 4, u64::MAX), Err(324));
    // Also when each try takes longer than the whole limit.
    assert_eq!(wake(0, 500, u64::MAX), Err(500));
    let mut wake = Wake::default();
    let mut again = |now| wake.again(Fault::NoAnswer, now);
    assert!(again(10) && again(20) && !again(5_000));
    assert_eq!(wake.failed(), 3);
}

#[test]
fn rails_that_stay_off_get_one_new_start() {
    let mut wake = Wake::default();
    assert!(wake.again(Fault::NoPower, 200), "it may have fallen asleep");
    assert!(!wake.again(Fault::NoPower, 400), "twice is a real fault");
    // Silent before and after the new start: its time to answer counts from there.
    let mut wake = Wake::default();
    assert!(wake.again(Fault::NoAnswer, 0));
    assert!(wake.again(Fault::NoPower, 210));
    assert!(wake.again(Fault::NoAnswer, 220) && wake.again(Fault::NoAnswer, 319) && !wake.again(Fault::NoAnswer, 320));
    assert!(!wake.again(Fault::NoPower, 330), "no second new start");
}

#[test]
fn nothing_missed_shows_each_draw_at_once() {
    let mut missed = Missed::new(SCREEN_WAITS_MS);
    assert_eq!(missed.take_due(Some(TURN), 5), Some(TURN));
    assert_eq!(missed.take_due(None, 5), None);
    assert_eq!((missed.is_behind(), missed.try_at_ms(), missed.shown()), (false, None, false));
}

/// The times of the tries for a panel that never powers on, woken only by
/// `try_at_ms`, from a first failure at 0.
fn tries(missed: &mut Missed) -> Vec<u64> {
    missed.failed(TURN, 0);
    let mut times = Vec::new();
    while let Some(at) = missed.try_at_ms() {
        assert_eq!(missed.take_due(None, at - 1), None, "not before it's due");
        assert_eq!(missed.take_due(None, at), Some(TURN));
        missed.failed(TURN, at);
        times.push(at);
        assert!(times.len() < 100, "it never gives up");
    }
    times
}

#[test]
fn an_update_that_failed_is_tried_again_a_few_times() {
    let mut missed = Missed::new(SCREEN_WAITS_MS);
    assert_eq!(tries(&mut missed), [250, 750, 1_750, 3_750, 7_750]);
    assert!(missed.is_behind(), "giving up doesn't make it shown");
    assert_eq!(missed.take_due(None, 1_000_000), None);
    assert_eq!(tries(&mut Missed::new(LOCK_WAITS_MS)), [250, 750, 1_750]);
    assert_eq!(tries(&mut Missed::new(&[])), []);
}

#[test]
fn after_giving_up_a_new_draw_or_an_input_tries_again() {
    let mut missed = Missed::new(SCREEN_WAITS_MS);
    tries(&mut missed);
    // The last failure was at 7,750 ms. Draws can't have tries faster than
    // the last wait, but each gets one, without another draw to wake it.
    assert_eq!(missed.take_due(Some(Change::Partial), 7_800), None);
    assert_eq!(missed.try_at_ms(), Some(11_750));
    assert_eq!(missed.take_due(None, 11_750), Some(TURN));
    missed.failed(TURN, 11_750);
    assert_eq!(missed.try_at_ms(), None);
    missed.input();
    assert_eq!(missed.take_due(None, 11_751), Some(TURN), "an input tries at once");
    missed.failed(TURN, 11_751);
    assert_eq!(missed.try_at_ms(), Some(12_001), "and starts the tries afresh");
}

#[test]
fn a_new_draw_waits_with_the_missed_one_and_both_show_in_one() {
    let mut missed = Missed::new(SCREEN_WAITS_MS);
    missed.failed(TURN, 0);
    assert_eq!(missed.take_due(Some(Change::Partial), 100), None);
    assert_eq!(missed.take_due(Some(Change::Screen), 200), None);
    assert_eq!(missed.take_due(None, 250), Some(Change::Screen));
    assert!(missed.shown(), "it was behind");
    assert_eq!((missed.is_behind(), missed.shown()), (false, false));
    assert_eq!(missed.take_due(Some(Change::Partial), 260), Some(Change::Partial));
}
