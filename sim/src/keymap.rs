//! Which keyboard key stands in for which reader key.

use kinda_ui::Key;
use sdl2::keyboard::Keycode;

/// The reader key that `keycode` emulates, if any.
pub fn key_for(keycode: Keycode) -> Option<Key> {
    Some(match keycode {
        Keycode::EQUALS | Keycode::PLUS | Keycode::KP_PLUS => Key::VolumeUp,
        Keycode::MINUS | Keycode::KP_MINUS => Key::VolumeDown,
        Keycode::P => Key::Power,
        Keycode::RETURN | Keycode::KP_ENTER => Key::Boot,
        Keycode::H => Key::Home,
        Keycode::LEFT => Key::Prev,
        Keycode::RIGHT => Key::Next,
        _ => return None,
    })
}

/// One line per key, for the help text the emulator prints at start.
pub const HELP: &str = "\
keys: +/= VOL+, - VOL-, P POWER, Enter BOOT, H HOME, Left PREV, Right NEXT
mouse: click to tap, hold to long-press, drag to swipe; D: panel preview (grays dithered); Z: real size or pixel for pixel;
B: battery 82, 20, 5, 2%; C: USB in or out;
U: with USB drive open, a PC connects, then ejects; K: card out or in; Esc quits";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reader_key_has_a_keyboard_key() {
        let keyboard = [
            Keycode::EQUALS,
            Keycode::MINUS,
            Keycode::P,
            Keycode::RETURN,
            Keycode::H,
            Keycode::LEFT,
            Keycode::RIGHT,
        ];
        let mapped: Vec<Key> = keyboard.into_iter().filter_map(key_for).collect();
        assert_eq!(mapped, Key::ALL);
    }

    #[test]
    fn other_keys_do_nothing() {
        assert_eq!(key_for(Keycode::A), None);
        assert_eq!(key_for(Keycode::ESCAPE), None);
    }
}
