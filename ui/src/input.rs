//! Turns raw input samples into the events screens act on: key presses and
//! holds, taps, long presses and swipes. Both platforms poll their hardware
//! (about every 20 ms), build an `Inputs`, and feed it here with the time.

use embedded_graphics::prelude::Point;

use crate::{Inputs, Key, SCREEN_SIZE};

/// Hold time for a long press, on a key or the screen.
pub const HOLD_MS: u64 = 600;
/// POWER sleeps only when held this long, so a brush against it does nothing.
pub const POWER_HOLD_MS: u64 = 1000;
/// A touch that moves less than this is still a tap.
const TAP_SLOP: i32 = 24;
/// A touch must travel this far to be a swipe.
const SWIPE_MIN: i32 = 80;
/// A swipe down that starts this close to the top is a pull-down, and a
/// swipe up this close to the bottom a pull-up.
pub const PULL_EDGE: i32 = 96;
/// Where the bottom edge band starts. Fits: the screen is 1216 px tall.
const PULL_UP_FROM: i32 = SCREEN_SIZE.height as i32 - PULL_EDGE;

/// Swipe directions, by the way the finger moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swipe {
    Left,
    Right,
    Up,
    Down,
}

/// What a screen reacts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A short key press.
    Key(Key),
    /// A key held for `HOLD_MS`.
    KeyHold(Key),
    Tap(Point),
    LongPress(Point),
    Swipe(Swipe),
    /// A swipe down from the top edge: opens the frontlight pull-down.
    PullDown,
    /// A swipe up from the bottom edge: opens the reader menu.
    PullUp,
}

/// A set of keys, one bit each by `Key as usize`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeySet(u8);

const _: () = assert!(Key::ALL.len() <= 8, "a KeySet holds 8 keys");

impl KeySet {
    pub const EMPTY: Self = Self(0);

    #[must_use]
    pub const fn with(self, key: Key) -> Self {
        Self(self.0 | 1 << key as u8)
    }

    #[must_use]
    pub const fn without(self, key: Key) -> Self {
        Self(self.0 & !(1 << key as u8))
    }

    #[must_use]
    pub const fn contains(self, key: Key) -> bool {
        self.0 & 1 << key as u8 != 0
    }
}

/// Whether a key has a hold action: HOME and POWER always, the others when
/// `extra` holds them (Controls set a hold). Those report a press on
/// release, so a hold doesn't also count as a press; the others report on
/// the way down, which keeps page turns fast.
const fn has_hold(key: Key, extra: KeySet) -> bool {
    matches!(key, Key::Home | Key::Power) || extra.contains(key)
}

/// How long a key must be held for its hold. POWER has no press at all: a
/// short press is ignored, and the hold fires while the key is still down.
const fn hold_ms(key: Key) -> u64 {
    match key {
        Key::Power => POWER_HOLD_MS,
        Key::Prev | Key::Next | Key::VolumeUp | Key::VolumeDown | Key::Home | Key::Boot => HOLD_MS,
    }
}

#[derive(Clone, Copy, Debug)]
struct Touch {
    start: Point,
    since: u64,
    /// Moved past the tap slop: it can't be a tap or a long press now.
    moved: bool,
    /// The long press already fired.
    held: bool,
}

/// The gesture recognizer. Keep one and call `update` with every sample.
#[derive(Debug, Default)]
pub struct Gestures {
    last: Inputs,
    /// When each key went down, by `Key as usize`.
    down_since: [u64; Key::ALL.len()],
    /// Keys whose hold already fired, one bit each.
    held: u8,
    touch: Option<Touch>,
    /// The first sample came: before it, keys already down (POWER held to
    /// wake the device) are ignored until released.
    started: bool,
    /// Keys besides HOME and POWER that have a hold (`Ui::hold_keys`).
    holds: KeySet,
    /// The keys that went down while they had a hold: a key keeps the way
    /// it started until released, so a change of `holds` mid-press can't
    /// fire its press twice or lose it.
    down_with_hold: KeySet,
}

impl Gestures {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets which keys besides HOME and POWER have a hold, from
    /// `Ui::hold_keys`. A key already down keeps the way it started.
    pub fn set_holds(&mut self, holds: KeySet) {
        self.holds = holds;
    }

    /// `update` after a stretch when nothing was polled and the screen
    /// changed: whatever went down, came up or is still down was aimed at
    /// the old screen, so only holding POWER is reported, and a finger or
    /// key still down does nothing until it's lifted.
    pub fn drop_presses(&mut self, now: Inputs, now_ms: u64, mut emit: impl FnMut(Event)) {
        self.update(now, now_ms, |event| {
            if event == Event::KeyHold(Key::Power) {
                emit(event);
            }
        });
        for key in Key::ALL {
            if key != Key::Power && now.is_pressed(key) {
                self.held |= 1 << key as usize;
            }
        }
        if let Some(touch) = &mut self.touch {
            touch.held = true;
        }
    }

    /// Takes the inputs at `now_ms` and reports each event to `emit`.
    pub fn update(&mut self, now: Inputs, now_ms: u64, mut emit: impl FnMut(Event)) {
        if !self.started {
            self.started = true;
            // Already down: counted as held, so neither a hold nor a
            // release press comes from it.
            for key in Key::ALL {
                if now.is_pressed(key) {
                    self.held |= 1 << key as usize;
                    self.last.set_pressed(key, true);
                }
            }
        }
        for key in Key::ALL {
            let (was, is) = (self.last.is_pressed(key), now.is_pressed(key));
            let i = key as usize;
            let bit = 1 << i;
            match (was, is) {
                (false, true) => {
                    self.down_since[i] = now_ms;
                    self.held &= !bit;
                    let with_hold = has_hold(key, self.holds);
                    self.down_with_hold = if with_hold { self.down_with_hold.with(key) } else { self.down_with_hold.without(key) };
                    if !with_hold {
                        emit(Event::Key(key));
                    }
                }
                (true, true) if self.down_with_hold.contains(key) && self.held & bit == 0 && now_ms.saturating_sub(self.down_since[i]) >= hold_ms(key) => {
                    self.held |= bit;
                    emit(Event::KeyHold(key));
                }
                (true, false) if self.down_with_hold.contains(key) && self.held & bit == 0 && key != Key::Power => emit(Event::Key(key)),
                _ => {}
            }
        }

        match (self.touch.as_mut(), now.touch) {
            (None, Some(p)) => self.touch = Some(Touch { start: p, since: now_ms, moved: false, held: false }),
            (Some(t), Some(p)) => {
                let d = p - t.start;
                t.moved |= d.x.abs() > TAP_SLOP || d.y.abs() > TAP_SLOP;
                if !t.moved && !t.held && now_ms - t.since >= HOLD_MS {
                    t.held = true;
                    emit(Event::LongPress(t.start));
                }
            }
            (Some(t), None) => {
                // Released: where the finger left is the last sample we saw.
                let end = self.last.touch.unwrap_or(t.start);
                let d = end - t.start;
                if t.held {
                    // The long press was the gesture.
                } else if d.x.abs().max(d.y.abs()) >= SWIPE_MIN {
                    let swipe = match (d.x.abs() >= d.y.abs(), d.x > 0, d.y > 0) {
                        (true, true, _) => Swipe::Right,
                        (true, false, _) => Swipe::Left,
                        (false, _, true) => Swipe::Down,
                        (false, _, false) => Swipe::Up,
                    };
                    emit(match swipe {
                        Swipe::Down if t.start.y < PULL_EDGE => Event::PullDown,
                        Swipe::Up if t.start.y >= PULL_UP_FROM => Event::PullUp,
                        Swipe::Down | Swipe::Up | Swipe::Left | Swipe::Right => Event::Swipe(swipe),
                    });
                } else if !t.moved {
                    emit(Event::Tap(t.start));
                }
                self.touch = None;
            }
            (None, None) => {}
        }
        self.last = now;
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;

    /// Feeds (time, inputs) samples after one with nothing down, and
    /// collects the events.
    fn run(samples: &[(u64, Inputs)]) -> Vec<Event> {
        run_from_start(&[&[(0, NONE)], samples].concat())
    }

    /// Feeds the samples from the very first one.
    fn run_from_start(samples: &[(u64, Inputs)]) -> Vec<Event> {
        let mut g = Gestures::new();
        let mut out = Vec::new();
        for &(t, i) in samples {
            g.update(i, t, |e| out.push(e));
        }
        out
    }

    fn touch(x: i32, y: i32) -> Inputs {
        Inputs { touch: Some(Point::new(x, y)), ..Inputs::default() }
    }

    fn key(k: Key) -> Inputs {
        let mut i = Inputs::default();
        i.set_pressed(k, true);
        i
    }

    const NONE: Inputs = Inputs { pressed: 0, touch: None };

    #[test]
    fn a_short_touch_is_a_tap_where_it_started() {
        let events = run(&[(0, touch(100, 200)), (20, touch(105, 210)), (40, NONE)]);
        assert_eq!(events, [Event::Tap(Point::new(100, 200))]);
    }

    #[test]
    fn a_held_touch_is_one_long_press_and_no_tap() {
        let events = run(&[(0, touch(100, 200)), (300, touch(100, 200)), (620, touch(101, 200)), (900, touch(101, 200)), (920, NONE)]);
        assert_eq!(events, [Event::LongPress(Point::new(100, 200))]);
    }

    #[test]
    fn a_long_move_is_a_swipe_along_its_main_axis() {
        let events = run(&[(0, touch(300, 600)), (40, touch(250, 500)), (80, touch(280, 380)), (100, NONE)]);
        assert_eq!(events, [Event::Swipe(Swipe::Up)]);
        let events = run(&[(0, touch(500, 600)), (40, touch(300, 620)), (60, NONE)]);
        assert_eq!(events, [Event::Swipe(Swipe::Left)]);
    }

    #[test]
    fn a_swipe_down_from_the_top_edge_is_a_pull_down() {
        let events = run(&[(0, touch(300, 30)), (40, touch(300, 200)), (60, NONE)]);
        assert_eq!(events, [Event::PullDown]);
        let events = run(&[(0, touch(300, 300)), (40, touch(300, 500)), (60, NONE)]);
        assert_eq!(events, [Event::Swipe(Swipe::Down)], "lower down it's a plain swipe");
    }

    #[test]
    fn a_swipe_up_from_the_bottom_edge_is_a_pull_up() {
        let events = run(&[(0, touch(300, 1180)), (40, touch(300, 1000)), (60, NONE)]);
        assert_eq!(events, [Event::PullUp]);
        let events = run(&[(0, touch(300, 1100)), (40, touch(300, 900)), (60, NONE)]);
        assert_eq!(events, [Event::Swipe(Swipe::Up)], "higher up it's a plain swipe");
        // The pull-down from the top is unchanged, and a long swipe up from
        // the bottom band to the top is still one pull-up.
        let events = run(&[(0, touch(300, 30)), (40, touch(300, 200)), (60, NONE)]);
        assert_eq!(events, [Event::PullDown]);
        let events = run(&[(0, touch(300, 1200)), (40, touch(300, 20)), (60, NONE)]);
        assert_eq!(events, [Event::PullUp]);
        let events = run(&[(0, touch(100, 1180)), (40, touch(300, 1170)), (60, NONE)]);
        assert_eq!(events, [Event::Swipe(Swipe::Right)], "sideways along the bottom");
    }

    #[test]
    fn a_key_given_a_hold_fires_on_release_or_as_a_hold() {
        let run_with = |holds: KeySet, samples: &[(u64, Inputs)]| {
            let mut g = Gestures::new();
            g.set_holds(holds);
            let mut out = Vec::new();
            for &(t, i) in [&[(0, NONE)], samples].concat().iter() {
                g.update(i, t, |e| out.push(e));
            }
            out
        };
        let next = KeySet::EMPTY.with(Key::Next);
        assert_eq!(run_with(next, &[(10, key(Key::Next)), (100, NONE)]), [Event::Key(Key::Next)]);
        assert_eq!(run_with(next, &[(10, key(Key::Next)), (700, key(Key::Next)), (900, NONE)]), [Event::KeyHold(Key::Next)]);
        // PREV has no hold: it still fires on the way down, and never holds.
        assert_eq!(run_with(next, &[(10, key(Key::Prev)), (700, key(Key::Prev)), (900, NONE)]), [Event::Key(Key::Prev)]);
    }

    /// A key keeps the way it went down when the holds change mid-press
    /// (a Controls pick, or the settings read after boot).
    #[test]
    fn holds_changed_mid_press_apply_from_the_next_press() {
        let next = KeySet::EMPTY.with(Key::Next);
        let mut g = Gestures::new();
        let mut out = Vec::new();
        g.update(NONE, 0, |e| out.push(e));
        g.update(key(Key::Next), 10, |e| out.push(e));
        g.set_holds(next);
        g.update(key(Key::Next), 700, |e| out.push(e));
        g.update(NONE, 800, |e| out.push(e));
        assert_eq!(out, [Event::Key(Key::Next)], "one press, no hold, no second press");
        out.clear();
        g.update(key(Key::Next), 900, |e| out.push(e));
        g.set_holds(KeySet::EMPTY);
        g.update(NONE, 1000, |e| out.push(e));
        assert_eq!(out, [Event::Key(Key::Next)], "a press that went down with a hold isn't lost");
        out.clear();
        g.update(key(Key::Next), 1100, |e| out.push(e));
        assert_eq!(out, [Event::Key(Key::Next)], "the new holds apply to the next press");
    }

    #[test]
    fn a_short_drag_is_nothing() {
        let events = run(&[(0, touch(100, 100)), (20, touch(150, 100)), (40, NONE)]);
        assert_eq!(events, []);
    }

    #[test]
    fn page_keys_fire_on_the_way_down() {
        let events = run(&[(0, key(Key::Next)), (20, key(Key::Next)), (900, key(Key::Next)), (920, NONE)]);
        assert_eq!(events, [Event::Key(Key::Next)]);
    }

    #[test]
    fn power_needs_a_one_second_hold() {
        assert_eq!(run(&[(0, key(Key::Power)), (900, key(Key::Power)), (920, NONE)]), []);
        assert_eq!(run(&[(0, key(Key::Power)), (1000, key(Key::Power)), (1500, key(Key::Power)), (1520, NONE)]), [Event::KeyHold(Key::Power)]);
    }

    #[test]
    fn dropped_presses_leave_only_power() {
        // Down before the gap and lifted in it, down across it, and first
        // seen after it: none of them count, nor does letting go later.
        let next = KeySet::EMPTY.with(Key::Next);
        for (before, at_gap) in [(touch(100, 200), NONE), (touch(100, 200), touch(100, 200)), (NONE, touch(100, 200)), (key(Key::Home), NONE), (key(Key::Home), key(Key::Home)), (NONE, key(Key::Next)), (NONE, key(Key::Prev))] {
            let mut g = Gestures::new();
            g.set_holds(next);
            let mut out = Vec::new();
            g.update(NONE, 0, |e| out.push(e));
            g.update(before, 10, |e| out.push(e));
            assert_eq!(out, []);
            g.drop_presses(at_gap, 1500, |e| out.push(e));
            g.update(at_gap, 3000, |e| out.push(e));
            g.update(NONE, 3020, |e| out.push(e));
            assert_eq!(out, [], "{before:?} then {at_gap:?}");
            // The next press counts again.
            g.update(touch(1, 2), 3100, |e| out.push(e));
            g.update(NONE, 3120, |e| out.push(e));
            assert_eq!(out, [Event::Tap(Point::new(1, 2))]);
        }
        // POWER held through the gap, or from inside it.
        for before in [key(Key::Power), NONE] {
            let mut g = Gestures::new();
            let mut out = Vec::new();
            g.update(NONE, 0, |e| out.push(e));
            g.update(before, 10, |e| out.push(e));
            g.drop_presses(key(Key::Power), 1500, |e| out.push(e));
            g.update(key(Key::Power), 2600, |e| out.push(e));
            assert_eq!(out, [Event::KeyHold(Key::Power)]);
        }
    }

    #[test]
    fn a_key_held_at_start_does_nothing_until_released() {
        assert_eq!(run_from_start(&[(0, key(Key::Power)), (1500, key(Key::Power)), (1600, NONE)]), []);
        assert_eq!(run_from_start(&[(0, key(Key::Home)), (100, NONE), (200, key(Key::Home)), (300, NONE)]), [Event::Key(Key::Home)]);
    }

    #[test]
    fn home_fires_on_release_or_as_a_hold() {
        assert_eq!(run(&[(0, key(Key::Home)), (100, NONE)]), [Event::Key(Key::Home)]);
        assert_eq!(run(&[(0, key(Key::Home)), (700, key(Key::Home)), (900, NONE)]), [Event::KeyHold(Key::Home)]);
    }
}
