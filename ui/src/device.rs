//! Device settings on the card, `/.kinda/device.json`: the frontlight,
//! power and the lock screen, and the display. Kept apart from `state.json`, which
//! the reader writes on every book change.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    cover::Fit,
    light::Light,
    storage::{Storage, StorageError},
};

const PATH: &str = "/.kinda/device.json";

/// Each group parses on its own (`lenient`): a bad value in one group gives
/// that group's defaults and keeps the others, so the next save doesn't
/// write defaults over settings that were fine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    #[serde(default, deserialize_with = "lenient")]
    pub light: Light,
    #[serde(default, deserialize_with = "lenient")]
    pub power: Power,
    #[serde(default, deserialize_with = "lenient")]
    pub display: Display,
}

/// A group as any JSON value, then as `T`, field by field: each field from
/// the file that fits replaces `T`'s default, and one that doesn't (a bad
/// type, a variant from newer firmware) keeps its default without losing its
/// neighbours. Unknown keys are skipped. Only JSON that doesn't parse at all
/// is an error. Errors are dropped on purpose: a bad value means its default.
fn lenient<'de, D: Deserializer<'de>, T: Serialize + DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    let Value::Object(file) = Value::deserialize(d)? else { return Ok(T::default()) };
    let Ok(mut merged @ Value::Object(_)) = serde_json::to_value(T::default()) else { return Ok(T::default()) };
    // Each trial reads the tree in place (`&Value` is a deserializer), so
    // nothing is copied; the file is capped at `MAX_FILE_BYTES`.
    for (key, value) in file {
        let Some(slot) = merged.get_mut(&key) else { continue };
        let old = core::mem::replace(slot, value);
        if T::deserialize(&merged).is_err()
            && let Some(slot) = merged.get_mut(&key)
        {
            *slot = old;
        }
    }
    Ok(T::deserialize(&merged).unwrap_or_default())
}

/// The file Kinda writes is about 150 bytes; anything far bigger is damaged,
/// and reading it as a JSON tree could use up the heap at every boot.
const MAX_FILE_BYTES: u64 = 4096;

/// Display settings (`13-settings-display.html`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// A full GC16 replaces the trimmed one on every this many screen
    /// changes (page turns and new screens; taps and overlays don't count).
    pub refresh_every: u8,
    /// How the panel turns a reader page.
    pub page_turn: PageTurn,
    /// Temporary tuning (remove once values are picked): the phase
    /// Aligned cuts erases before, one of `ALIGNED_CUT_FROM`.
    pub aligned_cut_from: u8,
    /// Temporary tuning (remove once values are picked): which transitions
    /// Aligned cuts.
    pub aligned_scope: AlignedScope,
}

/// Temporary tuning: the choices of "Aligned cut from", phases of the
/// trimmed GC16 (`kinda_panel::waveform::ALIGNED_CUT_PHASES`, kept the same).
pub const ALIGNED_CUT_FROM: [u8; 4] = [4, 8, 12, 16];
const DEFAULT_ALIGNED_CUT_FROM: u8 = 16;

/// Temporary tuning: which transitions Aligned cuts the erase of
/// (`kinda_panel::waveform::AlignedScope`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlignedScope {
    /// Only grays going to white: old text no longer darkens first.
    #[default]
    Edges,
    /// Every transition with an erase.
    All,
}

/// How the panel shows a reader page turn. Other screen changes always use
/// the trimmed GC16.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PageTurn {
    /// The trimmed GC16 as is: old and new text crossfade, with darker
    /// edges on both in between. The only crisp one so far (2026-12-12).
    /// Earlier builds offered Clear (clear-then-draw without bands); a file
    /// that saved it loads as this.
    #[default]
    #[serde(alias = "Clear")]
    Fade,
    /// The trimmed GC16 with part of the erase cut, tuned by
    /// `aligned_cut_from` and `aligned_scope`: shorter, and no bolder old
    /// text, but it left white specks inside black strokes on the panel.
    Aligned,
    /// Bands that start one after another across the page, the way the
    /// page turns; each clears the old text to white, then draws the new
    /// text from white.
    Sweep,
}

/// Today's cadence before M5, one of `REFRESH_EVERY`.
pub const DEFAULT_REFRESH_EVERY: u8 = 6;
const _: () = assert!(REFRESH_EVERY[2] == DEFAULT_REFRESH_EVERY);

impl Default for Display {
    fn default() -> Self {
        Self { refresh_every: DEFAULT_REFRESH_EVERY, page_turn: PageTurn::default(), aligned_cut_from: DEFAULT_ALIGNED_CUT_FROM, aligned_scope: AlignedScope::default() }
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
        match storage.size(PATH) {
            Ok(size) if size > MAX_FILE_BYTES => return Ok(Self::default()),
            Ok(_) => {}
            Err(StorageError::NotFound) => return Ok(Self::default()),
            Err(e) => return Err(e),
        }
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
        let refresh_every = if REFRESH_EVERY.contains(&self.display.refresh_every) { self.display.refresh_every } else { DEFAULT_REFRESH_EVERY };
        let aligned_cut_from = if ALIGNED_CUT_FROM.contains(&self.display.aligned_cut_from) { self.display.aligned_cut_from } else { DEFAULT_ALIGNED_CUT_FROM };
        let display = Display { refresh_every, aligned_cut_from, ..self.display };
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
        let device = Device { light: Light { on: true, brightness: 70, warmth: 10 }, power: Power { sleep_after_min: 30, lock: LockSource::Art, cover: Fit::Fit }, display: Display { refresh_every: 15, page_turn: PageTurn::Sweep, aligned_cut_from: 8, aligned_scope: AlignedScope::All } };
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
    fn a_bad_group_keeps_the_others() {
        let light = r#""light":{"on":true,"brightness":70,"warmth":10}"#;
        let power = r#""power":{"sleep_after_min":30,"lock":"Art","cover":"Fit"}"#;
        let display = r#""display":{"refresh_every":15}"#;
        let good = Device {
            light: Light { on: true, brightness: 70, warmth: 10 },
            power: Power { sleep_after_min: 30, lock: LockSource::Art, cover: Fit::Fit },
            display: Display { refresh_every: 15, ..Display::default() },
        };
        let file = |l: &str, p: &str, d: &str| alloc::format!("{{{l},{p},{d}}}");
        let load = |json: &str| Device::load(&mut MemStorage::with(&[(PATH, json.as_bytes())])).unwrap();
        assert_eq!(load(&file(light, power, display)), good);
        // A bad type in one group: that group's defaults, the rest kept.
        assert_eq!(load(&file(light, power, r#""display":{"refresh_every":"x"}"#)), Device { display: Display::default(), ..good });
        assert_eq!(load(&file(r#""light":{"on":"yes"}"#, power, display)), Device { light: Light::default(), ..good });
        assert_eq!(load(&file(light, r#""power":[1,2]"#, display)), Device { power: Power::default(), ..good });
        // One bad field keeps the rest of its group, and the group's own defaults.
        let newer = r#""power":{"sleep_after_min":30,"lock":"Calendar","cover":"Fit"}"#;
        assert_eq!(load(&file(light, newer, display)).power, Power { lock: LockSource::Book, ..good.power });
        let bad_min = r#""power":{"sleep_after_min":"x","lock":"Art","cover":"Fit"}"#;
        assert_eq!(load(&file(light, bad_min, display)).power, Power { sleep_after_min: 10, ..good.power });
        assert_eq!(load(&file(r#""light":{"on":true,"brightness":[],"warmth":10}"#, power, display)).light, Light { brightness: 40, ..good.light });
        // The whole file cut off: nothing parses, so all defaults.
        assert_eq!(load(&file(light, power, display)[..40]), Device::default());
        // Too big to be ours: all defaults, even with good groups in it, so it
        // never reaches the JSON tree.
        let pad = "0,".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
        assert_eq!(load(&alloc::format!(r#"{{{light},"pad":[{pad}0]}}"#)), Device::default());
    }

    #[test]
    fn the_page_turn_style_is_saved_and_fades_by_default() {
        let mut storage = MemStorage::default();
        let loaded = Device::load(&mut storage).unwrap().display;
        assert_eq!((loaded.page_turn, loaded.aligned_cut_from, loaded.aligned_scope), (PageTurn::Fade, 16, AlignedScope::Edges));
        let display = Display { page_turn: PageTurn::Aligned, aligned_cut_from: 12, aligned_scope: AlignedScope::All, ..Display::default() };
        Device { display, ..Device::default() }.save(&mut storage).unwrap();
        assert_eq!(Device::load(&mut storage).unwrap().display, display);
        let fifteen = Display { refresh_every: 15, ..Display::default() };
        // A file from before the setting: the defaults, the interval kept.
        let mut storage = MemStorage::with(&[(PATH, br#"{"display":{"refresh_every":15}}"#)]);
        assert_eq!(Device::load(&mut storage).unwrap().display, fifteen);
        // A style from newer firmware, and Clear from earlier: Fade.
        for json in [br#"{"display":{"refresh_every":15,"page_turn":"Curl"}}"#.as_slice(), br#"{"display":{"refresh_every":15,"page_turn":"Clear"}}"#] {
            let mut storage = MemStorage::with(&[(PATH, json)]);
            assert_eq!(Device::load(&mut storage).unwrap().display, fifteen);
            // Loading leaves the file as it is.
            assert_eq!(storage.read(PATH).unwrap(), json);
        }
        // Aligned and Sweep load as themselves.
        for (name, style) in [("Aligned", PageTurn::Aligned), ("Sweep", PageTurn::Sweep), ("Fade", PageTurn::Fade)] {
            let json = alloc::format!(r#"{{"display":{{"page_turn":"{name}"}}}}"#);
            assert_eq!(Device::load(&mut MemStorage::with(&[(PATH, json.as_bytes())])).unwrap().display.page_turn, style);
        }
        // An odd interval keeps the style; an odd cut phase, or a bad scope,
        // falls back to its default and keeps the rest.
        let mut storage = MemStorage::with(&[(PATH, br#"{"display":{"refresh_every":7,"page_turn":"Sweep","aligned_cut_from":5,"aligned_scope":"Some"}}"#)]);
        assert_eq!(Device::load(&mut storage).unwrap().display, Display { page_turn: PageTurn::Sweep, ..Display::default() });
    }

    #[test]
    fn a_full_refresh_comes_every_n_changes() {
        // Counted since the last full refresh: the 6th change is the full one.
        assert_eq!((0..30).find(|&since| Display::default().full_due(since)), Some(5));
        assert!(Display { refresh_every: 1, ..Display::default() }.full_due(0));
        // Lowered from 30 to 3 after 20 changes: the next one is full.
        assert!(Display { refresh_every: 3, ..Display::default() }.full_due(20));
        assert!(!Display { refresh_every: 30, ..Display::default() }.full_due(28));
        assert!(Display { refresh_every: 30, ..Display::default() }.full_due(29));
    }
}
