//! Controls settings (`13-settings-controls.html`): the reader's tap zones,
//! what PREV, NEXT and the volume keys do in the reader, and what holding
//! HOME does anywhere. Lists and go to keep their fixed keys (design: "Lists
//! have no focus cursor: PREV, NEXT and the volume keys page them").

use embedded_graphics::{prelude::*, primitives::Rectangle};
use serde::{Deserialize, Serialize};

use crate::Key;

/// What the user set. Saved in `device.json`; a missing field, or a value
/// from newer firmware, takes its default (see `device::lenient`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub tap_zones: TapZones,
    pub prev: KeyAction,
    pub next: KeyAction,
    pub volume_up: KeyAction,
    pub volume_down: KeyAction,
    pub hold_home: HoldHome,
}

impl Default for Controls {
    /// What the keys did before Controls existed.
    fn default() -> Self {
        Self {
            tap_zones: TapZones::LeftRight,
            prev: KeyAction::PrevPage,
            next: KeyAction::NextPage,
            volume_up: KeyAction::PrevPage,
            volume_down: KeyAction::NextPage,
            hold_home: HoldHome::Frontlight,
        }
    }
}

/// How the reader page splits into tap zones. One choice for now; the
/// setting has its own picker so more can come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TapZones {
    /// Left third previous, middle third menu, right third next.
    #[default]
    LeftRight,
}

/// The choices of "Tap zones", in picker order.
pub const TAP_ZONES: [TapZones; 1] = [TapZones::LeftRight];

/// What a mapped key does in the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyAction {
    PrevPage,
    NextPage,
    PrevChapter,
    NextChapter,
    Nothing,
}

/// The choices of a key picker, in the mockup's order (`13-settings-key`).
pub const KEY_ACTIONS: [KeyAction; 5] = [KeyAction::PrevPage, KeyAction::NextPage, KeyAction::PrevChapter, KeyAction::NextChapter, KeyAction::Nothing];

/// What holding HOME does, on any screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HoldHome {
    /// Opens the frontlight pull-down, as before Controls existed.
    #[default]
    Frontlight,
    /// The same as holding POWER: the lock screen, then off.
    Sleep,
    Nothing,
}

/// The choices of "Hold HOME", in picker order. No "Home screen": a short
/// HOME press already goes home.
pub const HOLD_HOME: [HoldHome; 3] = [HoldHome::Frontlight, HoldHome::Sleep, HoldHome::Nothing];

/// The keys whose reader action the user picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MappedKey {
    Prev,
    Next,
    VolumeUp,
    VolumeDown,
}

impl MappedKey {
    /// The key's mapping, if it has one. HOME, POWER and BOOT keep their
    /// fixed jobs.
    #[must_use]
    pub const fn of(key: Key) -> Option<Self> {
        match key {
            Key::Prev => Some(Self::Prev),
            Key::Next => Some(Self::Next),
            Key::VolumeUp => Some(Self::VolumeUp),
            Key::VolumeDown => Some(Self::VolumeDown),
            Key::Home | Key::Power | Key::Boot => None,
        }
    }
}

/// One row of the Controls screen, which opens its own picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    TapZones,
    Key(MappedKey),
    HoldHome,
}

impl Setting {
    /// The rows in the mockup's order.
    pub const ALL: [Setting; 6] = [
        Setting::TapZones,
        Setting::Key(MappedKey::Prev),
        Setting::Key(MappedKey::Next),
        Setting::Key(MappedKey::VolumeUp),
        Setting::Key(MappedKey::VolumeDown),
        Setting::HoldHome,
    ];
}

/// What a tap zone does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    PrevPage,
    Menu,
    NextPage,
}

impl TapZones {
    /// The zones over a screen of `size`. Together they cover it, without
    /// overlap; the Controls diagram draws the same list, scaled.
    #[must_use]
    pub fn zones(self, size: Size) -> [(Rectangle, Zone); 3] {
        match self {
            TapZones::LeftRight => {
                let third = size.width / 3;
                // The middle takes the remainder, so the outer zones match.
                let middle = size.width - 2 * third;
                // Fits: a third of a screen width (684 px) is far below i32::MAX.
                let (left_end, right_start) = (third as i32, (third + middle) as i32);
                [
                    (Rectangle::new(Point::zero(), Size::new(third, size.height)), Zone::PrevPage),
                    (Rectangle::new(Point::new(left_end, 0), Size::new(middle, size.height)), Zone::Menu),
                    (Rectangle::new(Point::new(right_start, 0), Size::new(third, size.height)), Zone::NextPage),
                ]
            }
        }
    }
}

impl Controls {
    /// What `key` does in the reader.
    #[must_use]
    pub const fn key(self, key: MappedKey) -> KeyAction {
        match key {
            MappedKey::Prev => self.prev,
            MappedKey::Next => self.next,
            MappedKey::VolumeUp => self.volume_up,
            MappedKey::VolumeDown => self.volume_down,
        }
    }

    /// These controls with `key` doing `action`.
    #[must_use]
    pub const fn with_key(self, key: MappedKey, action: KeyAction) -> Self {
        match key {
            MappedKey::Prev => Self { prev: action, ..self },
            MappedKey::Next => Self { next: action, ..self },
            MappedKey::VolumeUp => Self { volume_up: action, ..self },
            MappedKey::VolumeDown => Self { volume_down: action, ..self },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SCREEN_SIZE;

    #[test]
    fn the_defaults_are_what_the_keys_did_before() {
        let c = Controls::default();
        assert_eq!([MappedKey::Prev, MappedKey::Next, MappedKey::VolumeUp, MappedKey::VolumeDown].map(|k| c.key(k)), [KeyAction::PrevPage, KeyAction::NextPage, KeyAction::PrevPage, KeyAction::NextPage]);
        assert_eq!(c.hold_home, HoldHome::Frontlight);
        assert_eq!(c.tap_zones, TapZones::LeftRight);
    }

    #[test]
    fn with_key_changes_only_that_key() {
        let c = Controls::default().with_key(MappedKey::VolumeUp, KeyAction::NextChapter);
        assert_eq!(c.key(MappedKey::VolumeUp), KeyAction::NextChapter);
        assert_eq!(Controls { volume_up: KeyAction::PrevPage, ..c }, Controls::default());
        for key in [MappedKey::Prev, MappedKey::Next, MappedKey::VolumeUp, MappedKey::VolumeDown] {
            for action in KEY_ACTIONS {
                assert_eq!(Controls::default().with_key(key, action).key(key), action);
            }
        }
    }

    #[test]
    fn only_the_page_and_volume_keys_are_mapped() {
        assert_eq!(MappedKey::of(Key::Prev), Some(MappedKey::Prev));
        assert_eq!(MappedKey::of(Key::VolumeDown), Some(MappedKey::VolumeDown));
        for key in [Key::Home, Key::Power, Key::Boot] {
            assert_eq!(MappedKey::of(key), None);
        }
    }

    /// The zone a point falls in, first match.
    fn zone_at(zones: &[(Rectangle, Zone); 3], p: Point) -> Option<Zone> {
        zones.iter().find(|(r, _)| r.contains(p)).map(|&(_, z)| z)
    }

    #[test]
    fn left_and_right_splits_the_screen_in_thirds() {
        let zones = TapZones::LeftRight.zones(SCREEN_SIZE);
        let (w, h) = (SCREEN_SIZE.width as i32, SCREEN_SIZE.height as i32);
        assert_eq!(zone_at(&zones, Point::new(0, 0)), Some(Zone::PrevPage));
        assert_eq!(zone_at(&zones, Point::new(w / 3 - 1, h - 1)), Some(Zone::PrevPage));
        assert_eq!(zone_at(&zones, Point::new(w / 2, h / 2)), Some(Zone::Menu));
        assert_eq!(zone_at(&zones, Point::new(w - w / 3, 0)), Some(Zone::NextPage));
        assert_eq!(zone_at(&zones, Point::new(w - 1, h - 1)), Some(Zone::NextPage));
        // Every pixel is in exactly one zone, so no tap is lost or doubled.
        for size in [SCREEN_SIZE, Size::new(300, 300), Size::new(10, 4)] {
            let zones = TapZones::LeftRight.zones(size);
            let area: u32 = zones.iter().map(|(r, _)| r.size.width * r.size.height).sum();
            assert_eq!(area, size.width * size.height, "{size:?}");
            for x in 0..size.width as i32 {
                assert_eq!(zones.iter().filter(|(r, _)| r.contains(Point::new(x, 0))).count(), 1, "{size:?} x {x}");
            }
        }
    }
}
