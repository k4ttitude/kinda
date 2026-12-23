//! Device settings on the card, `/.kinda/device.json`: the frontlight,
//! power and the lock screen, the display, and the controls. Kept apart from `state.json`, which
//! the reader writes on every book change.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    controls::Controls,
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
    /// Added in M7: a file from before has none and loads the defaults.
    #[serde(default, deserialize_with = "lenient")]
    pub controls: Controls,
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

/// The file Kinda writes is about 900 bytes (the controls take most); anything far bigger is damaged,
/// and reading it as a JSON tree could use up the heap at every boot.
const MAX_FILE_BYTES: u64 = 4096;

/// Display settings (`13-settings-display.html`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// A full GC16 replaces the fast drive (`ALIGNED` for new screens,
    /// `turn_table`'s for page turns) on every this many screen changes (page
    /// turns and new screens; taps and overlays don't count).
    pub refresh_every: u8,
    /// Which table page turns drive with.
    pub turn_table: TurnTable,
}

/// "Page turns" in the Display settings: the panel table a page turn drives
/// with. The firmware and the simulator map it to
/// `kinda_panel::drive::TurnTable`. Test builds saved "Aligned" and
/// "`StrongBlack`" too: like any value that isn't one of these, they load as
/// `Standard` (see `lenient`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnTable {
    /// `STRONG_BLACK`: no flicker, but specks build up in black strokes until
    /// the next full refresh.
    #[default]
    Standard,
    /// `REDRIVE_BLACK`: black is drawn again on every turn. No specks seen,
    /// but the letters flicker.
    RedriveBlack,
}

impl TurnTable {
    /// The one a tap on the "Page turns" row switches to.
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            TurnTable::Standard => TurnTable::RedriveBlack,
            TurnTable::RedriveBlack => TurnTable::Standard,
        }
    }
}

/// Today's cadence before M5, one of `REFRESH_EVERY`.
pub const DEFAULT_REFRESH_EVERY: u8 = 6;
const _: () = assert!(REFRESH_EVERY[2] == DEFAULT_REFRESH_EVERY);

impl Default for Display {
    fn default() -> Self {
        Self { refresh_every: DEFAULT_REFRESH_EVERY, turn_table: TurnTable::default() }
    }
}

/// The choices of "Full refresh every", in screen changes. There's no
/// "never": the fast drive skips phases, so what it leaves builds up with
/// each update, and only the full GC16 clears it. The vendor firmware forces
/// one after 24 updates, and `CrossPoint` offers at most 30 pages.
pub const REFRESH_EVERY: [u8; 6] = [1, 3, 6, 10, 15, 30];

impl Display {
    /// Whether the next screen change gets the full GC16, after `since`
    /// changes with the fast drive.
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
        let display = Display { refresh_every, ..self.display };
        Self { light: self.light.clamped(), power: Power { sleep_after_min, ..self.power }, display, controls: self.controls.clamped() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        controls::{Area, Button, Command, Layout, Side, Slot},
        storage::MemStorage,
    };

    #[test]
    fn saves_and_loads_the_light() {
        let mut storage = MemStorage::default();
        assert_eq!(Device::load(&mut storage), Ok(Device::default()));
        let controls = Controls { layout: Layout::Two, prev_press: Command::PrevChapter, boot_hold: Command::Home, home_hold: Command::Sleep, middle_hold: Command::NextChapter, ..Controls::default() };
        let device = Device { light: Light { on: true, brightness: 70, warmth: 10 }, power: Power { sleep_after_min: 30, lock: LockSource::Art, cover: Fit::Fit }, display: Display { refresh_every: 15, ..Display::default() }, controls };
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
            controls: Controls::default(),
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

    /// Earlier builds saved a page turn style; every value of it loads,
    /// ignored, and the file isn't written.
    #[test]
    fn a_saved_page_turn_style_is_ignored() {
        for style in ["Fade", "Aligned", "Sweep", "Clear", "Curl"] {
            let json = alloc::format!(r#"{{"display":{{"refresh_every":15,"page_turn":"{style}"}}}}"#);
            let mut storage = MemStorage::with(&[(PATH, json.as_bytes())]);
            assert_eq!(Device::load(&mut storage).unwrap().display, Display { refresh_every: 15, ..Display::default() }, "{style}");
            assert_eq!(storage.read(PATH).unwrap(), json.as_bytes(), "{style}: not written");
        }
        // With the round 7 tuning fields too.
        let json = br#"{"display":{"refresh_every":3,"page_turn":"Aligned","aligned_cut_from":8,"aligned_scope":"All"}}"#;
        let mut storage = MemStorage::with(&[(PATH, json)]);
        assert_eq!(Device::load(&mut storage).unwrap().display, Display { refresh_every: 3, ..Display::default() });
        assert_eq!(storage.read(PATH).unwrap(), json);
    }

    /// A file from before M7 has no `controls`: the defaults, the rest kept,
    /// and loading writes nothing.
    #[test]
    fn a_file_without_controls_loads_the_default_controls() {
        let json = br#"{"light":{"on":true,"brightness":70,"warmth":10},"power":{"sleep_after_min":30,"lock":"Art","cover":"Fit"},"display":{"refresh_every":15}}"#;
        let mut storage = MemStorage::with(&[(PATH, json)]);
        let device = Device::load(&mut storage).unwrap();
        assert_eq!(device.controls, Controls::default());
        assert_eq!(device.display, Display { refresh_every: 15, ..Display::default() });
        assert_eq!(device.light, Light { on: true, brightness: 70, warmth: 10 });
        assert_eq!(storage.read(PATH).unwrap(), json);
    }

    /// A file from before POWER's press could be set: it does nothing, and
    /// the other controls are kept.
    #[test]
    fn controls_without_a_power_press_load_it_as_nothing() {
        let set = Controls::default().with(Slot::PowerPress, Command::Sleep).with(Slot::HomeHold, Command::Home);
        let mut json = serde_json::to_value(Device { controls: set, ..Device::default() }).unwrap();
        let load = |json: &serde_json::Value| Device::load(&mut MemStorage::with(&[(PATH, serde_json::to_vec(json).unwrap().as_slice())])).unwrap().controls;
        assert_eq!(load(&json), set);
        assert!(json["controls"].as_object_mut().unwrap().remove("power_press").is_some());
        assert_eq!(load(&json), set.with(Slot::PowerPress, Command::Nothing));
    }

    #[test]
    fn bad_controls_keep_their_good_fields() {
        let load = |json: &str| Device::load(&mut MemStorage::with(&[(PATH, json.as_bytes())])).unwrap();
        let picked = Controls::default().with(Slot::Press(Button::Next), Command::NextChapter).with(Slot::HomeHold, Command::Nothing).with(Slot::Hold(Area::Left), Command::PrevChapter);
        let good = r#"{"display":{"refresh_every":3},"controls":{"layout":"Three","next_press":"NextChapter","home_hold":"Nothing","left_hold":"PrevChapter"}}"#;
        assert_eq!(load(good).controls, picked);
        // A command from newer firmware, a bad type, null: each takes its
        // default, its neighbours stay.
        let with = |extra: &str| alloc::format!(r#"{{"controls":{{"next_press":"NextChapter","home_hold":"Nothing","left_hold":"PrevChapter",{extra}}}}}"#);
        for extra in [r#""prev_press":"Dictionary""#, r#""layout":"Four""#, r#""boot_hold":7"#, r#""volume_up_press":null"#, r#""right_tap":{"a":[]}"#] {
            assert_eq!(load(&with(extra)).controls, picked, "{extra}");
        }
        // A touch area set to a button-only command: its default.
        assert_eq!(load(&with(r#""right_tap":"Sleep""#)).controls, picked);
        assert_eq!(load(&with(r#""right_tap":"PrevPage""#)).controls, picked.with(Slot::Tap(Side::Right), Command::PrevPage));
        // Garbage in the group: the default controls, the other groups kept.
        for garbage in [r#""x""#, "[1,2]", "42", "null", r#"{"layout":{"a":[]}}"#] {
            let device = load(&alloc::format!(r#"{{"display":{{"refresh_every":3}},"controls":{garbage}}}"#));
            assert_eq!((device.controls, device.display.refresh_every), (Controls::default(), 3), "{garbage}");
        }
        // Cut off in the middle: nothing parses, all defaults.
        assert_eq!(load(&good[..good.len() - 30]), Device::default());
    }

    /// The file round 1 of M7 wrote (on the device since 2026-12-12, not in
    /// a release): its fields are unknown now, so the controls load as the
    /// defaults, the rest stays, and loading writes nothing.
    #[test]
    fn a_file_from_the_first_controls_build_loads_the_defaults() {
        let json = br#"{"light":{"on":true,"brightness":70,"warmth":10},"power":{"sleep_after_min":30,"lock":"Art","cover":"Fit"},"display":{"refresh_every":15},"controls":{"tap_zones":"LeftRight","prev":"PrevChapter","next":"NextPage","volume_up":"Nothing","volume_down":"NextPage","hold_home":"Sleep"}}"#;
        let mut storage = MemStorage::with(&[(PATH, json)]);
        let device = Device::load(&mut storage).unwrap();
        assert_eq!(device.controls, Controls::default());
        assert_eq!((device.display.refresh_every, device.power.sleep_after_min), (15, 30));
        assert_eq!(storage.read(PATH).unwrap(), json);
    }

    /// A saved page turn table loads. A missing, unknown or bad value, or one
    /// only test builds had, gives `Standard` and keeps the refresh interval.
    #[test]
    fn the_turn_table_loads_and_defaults_to_standard() {
        let load = |display: &str| Device::load(&mut MemStorage::with(&[(PATH, alloc::format!(r#"{{"display":{display}}}"#).as_bytes())])).unwrap().display;
        assert_eq!(Display::default().turn_table, TurnTable::Standard);
        assert_eq!(load(r#"{"refresh_every":3}"#), Display { refresh_every: 3, turn_table: TurnTable::Standard });
        assert_eq!(load(r#"{"refresh_every":3,"turn_table":"RedriveBlack"}"#), Display { refresh_every: 3, turn_table: TurnTable::RedriveBlack });
        for other in [r#""Standard""#, r#""Aligned""#, r#""StrongBlack""#, r#""Later""#, "7", "null", "[]"] {
            assert_eq!(load(&alloc::format!(r#"{{"refresh_every":3,"turn_table":{other}}}"#)), Display { refresh_every: 3, turn_table: TurnTable::Standard }, "{other}");
        }
        // The other way round: a bad interval keeps the table.
        for bad in ["7", r#""x""#] {
            let display = load(&alloc::format!(r#"{{"refresh_every":{bad},"turn_table":"RedriveBlack"}}"#));
            assert_eq!(display, Display { turn_table: TurnTable::RedriveBlack, ..Display::default() }, "{bad}");
        }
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
