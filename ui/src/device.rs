//! Device settings on the card, `/.kinda/device.json`: the frontlight,
//! power and the lock screen, and the display. Kept apart from `state.json`, which
//! the reader writes on every book change.

use serde::{Deserialize, Serialize};

use crate::{
    cover::Fit,
    light::Light,
    storage::{Storage, StorageError},
};

const PATH: &str = "/.kinda/device.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    #[serde(default)]
    pub light: Light,
    #[serde(default)]
    pub power: Power,
    #[serde(default)]
    pub display: Display,
}

/// Display settings (`13-settings-display.html`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// A full GC16 replaces the trimmed one on every this many screen
    /// changes (page turns and new screens; taps and overlays don't count).
    pub refresh_every: u8,
}

/// Today's cadence before M5, one of `REFRESH_EVERY`.
pub const DEFAULT_REFRESH_EVERY: u8 = 6;
const _: () = assert!(REFRESH_EVERY[2] == DEFAULT_REFRESH_EVERY);

impl Default for Display {
    fn default() -> Self {
        Self { refresh_every: DEFAULT_REFRESH_EVERY }
    }
}

/// The choices of "Full refresh every", in screen changes. There's no
/// "never": the trimmed GC16 skips phases, so what it leaves builds up with
/// each update, and only the full GC16 clears it. The vendor firmware forces
/// one after 24 updates, and `CrossPoint` offers at most 30 pages.
pub const REFRESH_EVERY: [u8; 6] = [1, 3, 6, 10, 15, 30];

impl Display {
    /// Whether the next screen change gets the full GC16, after `since`
    /// changes with the trimmed one.
    #[must_use]
    pub fn full_due(self, since: u32) -> bool {
        since.saturating_add(1) >= u32::from(self.refresh_every)
    }
}

/// Power settings (`13-settings-power.html`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    /// Minutes without input before Kinda sleeps; 0 never.
    pub sleep_after_min: u16,
    pub lock: LockSource,
    /// How the book cover fills the lock screen.
    pub cover: Fit,
}

impl Default for Power {
    fn default() -> Self {
        Self { sleep_after_min: 10, lock: LockSource::Book, cover: Fit::Crop }
    }
}

/// The choices of "Sleep after", in minutes; 0 is never.
pub const SLEEP_AFTER_MIN: [u16; 6] = [5, 10, 15, 30, 60, 0];

/// What the lock screen shows first. Each falls back to the next: the book
/// (unless finished or without a cover), an image from `/.kinda/sleep/`,
/// the built-in art.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LockSource {
    #[default]
    Book,
    Image,
    Art,
}

impl Device {
    /// The settings, for changing and writing back: a missing or damaged file
    /// gives the defaults, but a card error is an error, so a flaky read
    /// can't lead to writing defaults over the real file.
    pub fn load(storage: &mut impl Storage) -> Result<Self, StorageError> {
        match storage.read(PATH) {
            Ok(data) => Ok(serde_json::from_slice::<Device>(&data).unwrap_or_default().clamped()),
            Err(StorageError::NotFound) => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, storage: &mut impl Storage) -> Result<(), StorageError> {
        let json = serde_json::to_vec(self).map_err(|_| StorageError::Io)?;
        storage.write(PATH, &json)
    }

    fn clamped(self) -> Self {
        let sleep_after_min = if SLEEP_AFTER_MIN.contains(&self.power.sleep_after_min) { self.power.sleep_after_min } else { Power::default().sleep_after_min };
        let display = if REFRESH_EVERY.contains(&self.display.refresh_every) { self.display } else { Display::default() };
        Self { light: self.light.clamped(), power: Power { sleep_after_min, ..self.power }, display }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MemStorage;

    #[test]
    fn saves_and_loads_the_light() {
        let mut storage = MemStorage::default();
        assert_eq!(Device::load(&mut storage), Ok(Device::default()));
        let device = Device { light: Light { on: true, brightness: 70, warmth: 10 }, power: Power { sleep_after_min: 30, lock: LockSource::Art, cover: Fit::Fit }, display: Display { refresh_every: 15 } };
        device.save(&mut storage).unwrap();
        assert_eq!(Device::load(&mut storage), Ok(device));
    }

    #[test]
    fn a_damaged_file_gives_defaults_and_odd_values_are_clamped() {
        let mut storage = MemStorage::with(&[(PATH, b"{not json")]);
        assert_eq!(Device::load(&mut storage), Ok(Device::default()));
        let mut storage = MemStorage::with(&[(PATH, br#"{"light":{"on":true,"brightness":0,"warmth":180}}"#)]);
        assert_eq!(Device::load(&mut storage).unwrap().light, Light { on: true, brightness: 1, warmth: 100 });
        // Power settings missing or odd: the defaults.
        let mut storage = MemStorage::with(&[(PATH, br#"{"power":{"sleep_after_min":7,"cover":"Fit"}}"#)]);
        assert_eq!(Device::load(&mut storage).unwrap().power, Power { cover: Fit::Fit, ..Power::default() });
        // A refresh interval that isn't a choice (0 would be "never"): the default.
        for odd in [br#"{"display":{"refresh_every":0}}"#.as_slice(), br#"{"display":{"refresh_every":7}}"#, br#"{"display":{"refresh_every":"x"}}"#] {
            let mut storage = MemStorage::with(&[(PATH, odd)]);
            assert_eq!(Device::load(&mut storage).unwrap().display, Display::default());
        }
    }

    #[test]
    fn a_full_refresh_comes_every_n_changes() {
        // Counted since the last full refresh: the 6th change is the full one.
        assert_eq!((0..30).find(|&since| Display::default().full_due(since)), Some(5));
        assert!(Display { refresh_every: 1 }.full_due(0));
        // Lowered from 30 to 3 after 20 changes: the next one is full.
        assert!(Display { refresh_every: 3 }.full_due(20));
        assert!(!Display { refresh_every: 30 }.full_due(28));
        assert!(Display { refresh_every: 30 }.full_due(29));
    }
}
