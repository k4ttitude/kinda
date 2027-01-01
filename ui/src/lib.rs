//! Kinda's user interface. It draws on any embedded-graphics `DrawTarget`, so
//! the firmware and the desktop emulator run the same code.

#![no_std]

extern crate alloc;

pub mod fonts;
pub mod gfx;
pub mod glyphcache;
pub mod clock;
pub mod controls;
pub mod cover;
pub mod device;
pub mod dict;
pub mod input;
pub mod library;
pub mod light;
pub mod nav;
pub mod net;
mod placeholder;
pub mod power;
pub mod reader;
pub mod ruled;
mod screens;
pub mod stats;
pub mod statusbar;
pub mod storage;
mod strings;
pub mod view;

pub use input::{Event, Gestures};
pub use nav::{Refresh, Ui};

use embedded_graphics::prelude::{Point, Size};

/// The screen in portrait, in pixels.
pub const SCREEN_SIZE: Size = Size::new(684, 1216);

/// Every key the reader has: the side keys, BOOT on the back, and the three
/// touch keys on the bezel below the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    VolumeUp,
    VolumeDown,
    Power,
    Boot,
    Home,
    Prev,
    Next,
}

impl Key {
    /// All keys.
    pub const ALL: [Key; 7] = [
        Key::VolumeUp,
        Key::VolumeDown,
        Key::Power,
        Key::Boot,
        Key::Home,
        Key::Prev,
        Key::Next,
    ];

    /// The name printed on the key, or next to it.
    pub const fn label(self) -> &'static str {
        match self {
            Key::VolumeUp => "VOL+",
            Key::VolumeDown => "VOL-",
            Key::Power => "POWER",
            Key::Boot => "BOOT",
            Key::Home => "HOME",
            Key::Prev => "PREV",
            Key::Next => "NEXT",
        }
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The state of every input at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// One bit per key, `Key::bit`.
    pressed: u8,
    /// Where the screen is touched, in screen pixels.
    pub touch: Option<Point>,
}

impl Inputs {
    pub fn is_pressed(&self, key: Key) -> bool {
        self.pressed & key.bit() != 0
    }

    pub fn set_pressed(&mut self, key: Key, pressed: bool) {
        if pressed {
            self.pressed |= key.bit();
        } else {
            self.pressed &= !key.bit();
        }
    }

    /// The keys that are down, in `Key::ALL` order.
    pub fn pressed_keys(&self) -> impl Iterator<Item = Key> + '_ {
        Key::ALL.into_iter().filter(|&key| self.is_pressed(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_independent() {
        let mut inputs = Inputs::default();
        inputs.set_pressed(Key::Power, true);
        inputs.set_pressed(Key::Next, true);
        assert!(inputs.is_pressed(Key::Power));
        assert!(inputs.is_pressed(Key::Next));
        assert!(!inputs.is_pressed(Key::Home));

        inputs.set_pressed(Key::Power, false);
        assert!(!inputs.is_pressed(Key::Power));
        assert!(inputs.is_pressed(Key::Next));
    }

    #[test]
    fn pressed_keys_in_order() {
        let mut inputs = Inputs::default();
        inputs.set_pressed(Key::Next, true);
        inputs.set_pressed(Key::VolumeUp, true);
        let mut keys = inputs.pressed_keys();
        assert_eq!(keys.next(), Some(Key::VolumeUp));
        assert_eq!(keys.next(), Some(Key::Next));
        assert_eq!(keys.next(), None);
    }

    #[test]
    fn every_key_has_its_own_bit() {
        let bits = Key::ALL.map(Key::bit);
        for (i, a) in bits.iter().enumerate() {
            for b in &bits[i + 1..] {
                assert_eq!(a & b, 0);
            }
        }
    }
}
