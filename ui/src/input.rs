//! Turns raw input samples into the events screens act on: key presses and
//! holds, taps, long presses and swipes. Both platforms poll their hardware
//! (about every 20 ms), build an `Inputs`, and feed it here with the time.

use embedded_graphics::prelude::Point;

use crate::{Inputs, Key};

/// Hold time for a long press, on a key or the screen.
pub const HOLD_MS: u64 = 600;
/// POWER sleeps only when held this long, so a brush against it does nothing.
pub const POWER_HOLD_MS: u64 = 1000;
/// A touch that moves less than this is still a tap.
const TAP_SLOP: i32 = 24;
/// A touch must travel this far to be a swipe.
const SWIPE_MIN: i32 = 80;
/// A swipe down that starts this close to the top is a pull-down.
pub const PULL_EDGE: i32 = 96;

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
}

/// Whether a key has a hold action. Those report a press on release, so a
/// hold doesn't also count as a press; the others report on the way down,
/// which keeps page turns fast.
const fn has_hold(key: Key) -> bool {
    matches!(key, Key::Home | Key::Power)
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
}

impl Gestures {
    pub fn new() -> Self {
        Self::default()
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
                    if !has_hold(key) {
                        emit(Event::Key(key));
                    }
                }
                (true, true) if has_hold(key) && self.held & bit == 0 && now_ms.saturating_sub(self.down_since[i]) >= hold_ms(key) => {
                    self.held |= bit;
                    emit(Event::KeyHold(key));
                }
                (true, false) if has_hold(key) && self.held & bit == 0 && key != Key::Power => emit(Event::Key(key)),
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
                    emit(if swipe == Swipe::Down && t.start.y < PULL_EDGE { Event::PullDown } else { Event::Swipe(swipe) });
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
