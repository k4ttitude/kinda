//! Controls settings (`13-settings-controls.html`): the tap zone diagram,
//! one "Value >" row per setting, and the check-mark picker each row opens
//! (`13-settings-key.html`, design rule 8b).

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{open, strip};
use crate::{
    SCREEN_SIZE,
    controls::{Controls, HOLD_HOME, HoldHome, KEY_ACTIONS, KeyAction, MappedKey, Setting, TAP_ZONES, TapZones, Zone},
    nav::{Action, Screen},
    strings as s,
    view::{Frame, Row},
};

/// A row's label, and the picker's header.
const fn setting_label(setting: Setting) -> &'static str {
    match setting {
        Setting::TapZones => s::TAP_ZONES,
        Setting::Key(MappedKey::Prev) => s::PREV_KEY,
        Setting::Key(MappedKey::Next) => s::NEXT_KEY,
        Setting::Key(MappedKey::VolumeUp) => s::VOLUME_UP,
        Setting::Key(MappedKey::VolumeDown) => s::VOLUME_DOWN,
        Setting::HoldHome => s::HOLD_HOME,
    }
}

const fn tap_zones_label(zones: TapZones) -> &'static str {
    match zones {
        TapZones::LeftRight => s::LEFT_AND_RIGHT,
    }
}

const fn key_action_label(action: KeyAction) -> &'static str {
    match action {
        KeyAction::PrevPage => s::PREVIOUS_PAGE,
        KeyAction::NextPage => s::NEXT_PAGE,
        KeyAction::PrevChapter => s::PREVIOUS_CHAPTER,
        KeyAction::NextChapter => s::NEXT_CHAPTER,
        KeyAction::Nothing => s::NOTHING,
    }
}

const fn hold_home_label(hold: HoldHome) -> &'static str {
    match hold {
        HoldHome::Frontlight => s::FRONTLIGHT,
        HoldHome::Sleep => s::SLEEP,
        HoldHome::Nothing => s::NOTHING,
    }
}

const fn zone_label(zone: Zone) -> &'static str {
    match zone {
        Zone::PrevPage => s::ZONE_PREVIOUS,
        Zone::Menu => s::ZONE_MENU,
        Zone::NextPage => s::ZONE_NEXT,
    }
}

/// What a row shows as its value.
const fn value_label(controls: Controls, setting: Setting) -> &'static str {
    match setting {
        Setting::TapZones => tap_zones_label(controls.tap_zones),
        Setting::Key(key) => key_action_label(controls.key(key)),
        Setting::HoldHome => hold_home_label(controls.hold_home),
    }
}

pub fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, controls: Controls) {
    strip(frame, false);
    frame.header(s::CONTROLS, true);
    // The diagram follows the tap zone choice.
    let zones = controls.tap_zones.zones(SCREEN_SIZE).map(|(area, zone)| (area, zone_label(zone)));
    frame.zone_diagram(&zones);
    let rows = Setting::ALL.map(|setting| Row::link(setting_label(setting), open(Screen::ControlPick(setting))).value(value_label(controls, setting)));
    frame.rows(&rows);
}

/// The choices of one Controls row, the current one checked. A pick saves
/// and goes back.
pub fn pick<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, controls: Controls, setting: Setting) {
    strip(frame, false);
    frame.header(setting_label(setting), true);
    match setting {
        Setting::TapZones => choices(frame, TAP_ZONES, controls.tap_zones, tap_zones_label, |tap_zones| Controls { tap_zones, ..controls }),
        Setting::Key(key) => choices(frame, KEY_ACTIONS, controls.key(key), key_action_label, |action| controls.with_key(key, action)),
        Setting::HoldHome => choices(frame, HOLD_HOME, controls.hold_home, hold_home_label, |hold_home| Controls { hold_home, ..controls }),
    }
}

/// A check-mark list of `options`: each row sets the controls `with` gives
/// for it. A fixed array, so a draw allocates nothing.
fn choices<D: DrawTarget<Color = Gray4>, T: Copy + PartialEq, const N: usize>(
    frame: &mut Frame<'_, D>,
    options: [T; N],
    current: T,
    label: fn(T) -> &'static str,
    with: impl Fn(T) -> Controls,
) {
    let rows = options.map(|option| Row::choice(label(option), Action::SetControls(with(option)), option == current));
    frame.rows(&rows);
}
