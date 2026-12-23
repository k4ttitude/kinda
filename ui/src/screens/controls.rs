//! Controls settings (`13-settings-controls*.html`), in two tabs: the touch
//! areas with their diagram, then a row for each key. A key's row shows its
//! press and its hold and opens a screen with those two settings. Each
//! setting is a "Value >" row that opens a check-mark picker
//! (`13-settings-key.html`, design rule 8b), which lists only what that
//! input may do.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{foot_note, open, strip};
use crate::{
    Key, SCREEN_SIZE,
    controls::{Area, Button, Command, Controls, LAYOUTS, Layout, Setting, Side, Slot, TapCommand},
    gfx::text::Buf,
    nav::{Action, Screen},
    strings as s,
    view::{Frame, Row},
};

/// The Controls screen's tabs.
pub const PAGES: u8 = s::CONTROLS_TABS.len() as u8;

/// The Keys tab's rows: the page keys, then the others.
const KEYS: [Key; 7] = [Key::Prev, Key::Next, Key::VolumeUp, Key::VolumeDown, Key::Boot, Key::Home, Key::Power];

/// What a key does when pressed, or when held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binding {
    /// The user sets it.
    Slot(Slot),
    /// The firmware does this whatever the settings say.
    Fixed(Command),
}

impl Binding {
    const fn command(self, controls: &Controls) -> Command {
        match self {
            Binding::Slot(slot) => controls.get(slot),
            Binding::Fixed(command) => command,
        }
    }
}

/// `key`'s press and hold.
const fn bindings(key: Key) -> [Binding; 2] {
    match (key, Button::of(key)) {
        (_, Some(button)) => [Binding::Slot(Slot::Press(button)), Binding::Slot(Slot::ButtonHold(button))],
        (Key::Home, None) => [Binding::Fixed(Command::Home), Binding::Slot(Slot::HomeHold)],
        // Only POWER is left: `Button::of` has the others.
        (Key::Power | Key::Prev | Key::Next | Key::VolumeUp | Key::VolumeDown | Key::Boot, None) => [Binding::Slot(Slot::PowerPress), Binding::Fixed(Command::Sleep)],
    }
}

const fn key_label(key: Key) -> &'static str {
    match key {
        Key::Prev => s::KEY_PREV,
        Key::Next => s::KEY_NEXT,
        Key::VolumeUp => s::KEY_VOLUME_UP,
        Key::VolumeDown => s::KEY_VOLUME_DOWN,
        Key::Boot => s::KEY_BOOT,
        Key::Home => s::KEY_HOME,
        Key::Power => s::KEY_POWER,
    }
}

/// Bytes for "Hold: " and the longest command's name.
type HoldLine = Buf<32>;

/// The value of `key`'s row: its press, then "Hold: ...". An action set to
/// Nothing is left out, and a key with neither shows "–".
fn key_lines(controls: &Controls, key: Key) -> (Option<&'static str>, Option<HoldLine>) {
    let [press, hold] = bindings(key).map(|binding| binding.command(controls)).map(|command| (command != Command::Nothing).then(|| command_label(command)));
    let hold = hold.map(|label| {
        let mut line = HoldLine::new();
        line.write_cut(format_args!("{}: {label}", s::HOLD));
        line
    });
    (press, hold)
}

/// The touch area rows for `layout`: the middle area only in three.
fn area_rows(layout: Layout) -> &'static [Setting] {
    match layout {
        Layout::Three => &[
            Setting::Layout,
            Setting::Bind(Slot::Tap(Side::Left)),
            Setting::Bind(Slot::Hold(Area::Left)),
            Setting::Bind(Slot::Hold(Area::Middle)),
            Setting::Bind(Slot::Tap(Side::Right)),
            Setting::Bind(Slot::Hold(Area::Right)),
        ],
        Layout::Two => &[
            Setting::Layout,
            Setting::Bind(Slot::Tap(Side::Left)),
            Setting::Bind(Slot::Hold(Area::Left)),
            Setting::Bind(Slot::Tap(Side::Right)),
            Setting::Bind(Slot::Hold(Area::Right)),
        ],
    }
}

/// A row's label, and the picker's header.
const fn setting_label(setting: Setting) -> &'static str {
    match setting {
        Setting::Layout => s::LAYOUT_ROW,
        Setting::Bind(slot) => match slot {
            Slot::Tap(Side::Left) => s::LEFT_TAP,
            Slot::Tap(Side::Right) => s::RIGHT_TAP,
            Slot::Hold(Area::Left) => s::LEFT_HOLD,
            Slot::Hold(Area::Middle) => s::MIDDLE_HOLD,
            Slot::Hold(Area::Right) => s::RIGHT_HOLD,
            Slot::Press(Button::Prev) => s::PREV_PRESS,
            Slot::Press(Button::Next) => s::NEXT_PRESS,
            Slot::Press(Button::VolumeUp) => s::VOLUME_UP_PRESS,
            Slot::Press(Button::VolumeDown) => s::VOLUME_DOWN_PRESS,
            Slot::Press(Button::Boot) => s::BOOT_PRESS,
            Slot::ButtonHold(Button::Prev) => s::PREV_HOLD,
            Slot::ButtonHold(Button::Next) => s::NEXT_HOLD,
            Slot::ButtonHold(Button::VolumeUp) => s::VOLUME_UP_HOLD,
            Slot::ButtonHold(Button::VolumeDown) => s::VOLUME_DOWN_HOLD,
            Slot::ButtonHold(Button::Boot) => s::BOOT_HOLD,
            Slot::HomeHold => s::HOME_HOLD,
            Slot::PowerPress => s::POWER_PRESS,
        },
    }
}

const fn layout_label(layout: Layout) -> &'static str {
    match layout {
        Layout::Three => s::THREE_AREAS,
        Layout::Two => s::TWO_AREAS,
    }
}

pub(crate) const fn command_label(command: Command) -> &'static str {
    match command {
        Command::PrevPage => s::PREVIOUS_PAGE,
        Command::NextPage => s::NEXT_PAGE,
        Command::PrevChapter => s::PREVIOUS_CHAPTER,
        Command::NextChapter => s::NEXT_CHAPTER,
        Command::Nothing => s::NOTHING,
        Command::Home => s::HOME,
        Command::ReaderMenu => s::READER_MENU,
        Command::Frontlight => s::FRONTLIGHT,
        Command::Sleep => s::SLEEP,
    }
}

/// What a row shows as its value.
const fn value_label(controls: &Controls, setting: Setting) -> &'static str {
    match setting {
        Setting::Layout => layout_label(controls.layout),
        Setting::Bind(slot) => command_label(controls.get(slot)),
    }
}

/// The rows of `settings`, each opening its picker.
fn setting_rows<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, controls: &Controls, settings: &[Setting]) {
    for (i, &setting) in settings.iter().enumerate() {
        let row = Row::link(setting_label(setting), open(Screen::ControlPick(setting))).value(value_label(controls, setting));
        frame.row(&row, i + 1 < settings.len());
    }
}

pub fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, controls: Controls, page: u8) {
    strip(frame, false);
    frame.header(s::CONTROLS, true);
    frame.tabs(&s::CONTROLS_TABS, page);
    if page == 0 {
        // The diagram shows the chosen layout and what each tap does.
        let zones = controls.layout.zones(SCREEN_SIZE).map(|(rect, area)| {
            let label = match controls.tap(area) {
                TapCommand::Run(command) => command_label(command),
                TapCommand::Menu => s::ZONE_MENU,
            };
            (rect, label)
        });
        frame.zone_diagram(zones);
        setting_rows(frame, &controls, area_rows(controls.layout));
        if controls.layout == Layout::Two {
            foot_note(frame, s::TWO_AREAS_NOTE);
        }
    } else {
        for (i, &key) in KEYS.iter().enumerate() {
            let (press, hold) = key_lines(&controls, key);
            let hold = hold.as_ref().map(Buf::as_str);
            let row = Row::link(key_label(key), open(Screen::ControlKey(key)));
            let row = match press {
                Some(press) => row.values(press, hold),
                None => row.values(hold.unwrap_or(s::NO_ACTION), None),
            };
            frame.row(&row, i + 1 < KEYS.len());
        }
    }
}

/// One key's press and hold (`13-settings-controls-key.html`). One that the
/// firmware fixes shows without a chevron and takes no tap.
pub fn key<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, controls: Controls, key: Key) {
    strip(frame, false);
    frame.header(key_label(key), true);
    let [press, hold] = bindings(key);
    for (label, binding, divider) in [(s::PRESS, press, true), (s::HOLD, hold, false)] {
        let row = match binding {
            Binding::Slot(slot) => Row::link(label, open(Screen::ControlPick(Setting::Bind(slot)))),
            Binding::Fixed(_) => Row { action: None, ..Row::act(label, Action::Nothing) },
        };
        frame.row(&row.value(command_label(binding.command(&controls))), divider);
    }
    foot_note(frame, s::HOLD_NOTE);
}

/// The choices of one Controls row, the current one checked. A pick saves
/// and goes back.
pub fn pick<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, controls: Controls, setting: Setting) {
    strip(frame, false);
    frame.header(setting_label(setting), true);
    match setting {
        Setting::Layout => {
            let rows = LAYOUTS.map(|layout| Row::choice(layout_label(layout), Action::SetControls(Controls { layout, ..controls }), layout == controls.layout));
            frame.rows(&rows);
        }
        Setting::Bind(slot) => {
            let current = controls.get(slot);
            let choices = slot.choices();
            for (i, &command) in choices.iter().enumerate() {
                let row = Row::choice(command_label(command), Action::SetControls(controls.with(slot, command)), command == current);
                frame.row(&row, i + 1 < choices.len());
            }
            if matches!(slot, Slot::ButtonHold(_)) {
                foot_note(frame, s::HOLD_NOTE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec::Vec};

    use super::*;
    use crate::{
        gfx::{IconSize, text},
        view::{CONTENT_WIDTH, NullTarget},
    };

    /// The slots the Keys tab leads to, in order.
    fn key_slots() -> Vec<Slot> {
        KEYS.into_iter()
            .flat_map(bindings)
            .filter_map(|binding| match binding {
                Binding::Slot(slot) => Some(slot),
                Binding::Fixed(_) => None,
            })
            .collect()
    }

    /// Every tab, key screen and picker fits the screen at once: its rows,
    /// foot note and tabs don't meet.
    #[test]
    fn every_tab_key_and_picker_fits() {
        let fits = |what: &dyn core::fmt::Debug, build: &dyn Fn(&mut Frame<'_, NullTarget>)| {
            let mut target = NullTarget;
            let mut frame = Frame::draw(&mut target);
            build(&mut frame);
            assert!(frame.rest().size.height > 0, "{what:?} overflows");
        };
        for layout in [Layout::Three, Layout::Two] {
            let controls = Controls { layout, ..Controls::default() };
            for page in 0..PAGES {
                fits(&(layout, page), &|frame| settings(frame, controls, page));
            }
        }
        for which in KEYS {
            fits(&which, &|frame| key(frame, Controls::default(), which));
        }
        for setting in area_rows(Layout::Three).iter().copied().chain(key_slots().into_iter().map(Setting::Bind)) {
            fits(&setting, &|frame| pick(frame, Controls::default(), setting));
        }
    }

    #[test]
    fn the_rows_cover_every_slot_once() {
        let areas = area_rows(Layout::Three).iter().filter_map(|&s| match s {
            Setting::Bind(slot) => Some(slot),
            Setting::Layout => None,
        });
        let slots: Vec<Slot> = areas.chain(key_slots()).collect();
        assert_eq!(slots.len(), Slot::ALL.len());
        for (i, slot) in slots.iter().enumerate() {
            assert!(!slots[i + 1..].contains(slot), "{slot:?} twice");
        }
        assert!(!area_rows(Layout::Two).contains(&Setting::Bind(Slot::Hold(Area::Middle))), "no middle area in two");
        assert!(Key::ALL.iter().all(|key| KEYS.contains(key)), "every key has a row");
    }

    fn lines(controls: &Controls, key: Key) -> (Option<&'static str>, Option<String>) {
        let (press, hold) = key_lines(controls, key);
        (press, hold.map(|line| String::from(line.as_str())))
    }

    #[test]
    fn a_key_row_leaves_out_what_is_not_set() {
        let hold = |text: &str| Some(String::from(text));
        let c = Controls::default().with(Slot::ButtonHold(Button::Next), Command::NextChapter).with(Slot::Press(Button::VolumeDown), Command::Nothing).with(Slot::ButtonHold(Button::VolumeDown), Command::ReaderMenu);
        assert_eq!(lines(&c, Key::Prev), (Some("Previous page"), None));
        assert_eq!(lines(&c, Key::Next), (Some("Next page"), hold("Hold: Next chapter")));
        assert_eq!(lines(&c, Key::VolumeDown), (None, hold("Hold: Reader menu")));
        assert_eq!(lines(&c, Key::Boot), (None, None));
        // The fixed halves show whatever is set beside them.
        assert_eq!(lines(&c, Key::Home), (Some("Home"), hold("Hold: Frontlight")));
        assert_eq!(lines(&c, Key::Power), (None, hold("Hold: Sleep")));
        assert_eq!(lines(&c.with(Slot::HomeHold, Command::Nothing), Key::Home), (Some("Home"), None));
    }

    #[test]
    fn every_key_line_fits_beside_the_longest_label() {
        let label = KEYS.into_iter().map(|key| text::REGULAR_30.width(key_label(key))).max().expect("seven keys");
        // The label, a 24 px gap, the value, a gap and the chevron.
        let room = CONTENT_WIDTH as i32 - label - 24 - 24 - IconSize::M as i32;
        for command in Command::ALL {
            for key in KEYS {
                let controls = key_slots().into_iter().fold(Controls::default(), |c, slot| c.with(slot, command));
                let (press, hold) = lines(&controls, key);
                let full = alloc::format!("Hold: {}", command_label(command));
                // Whole, not cut to the buffer.
                assert!(key == Key::Power || command == Command::Nothing || hold.as_ref() == Some(&full), "{hold:?}");
                for line in press.into_iter().chain(hold.as_deref()) {
                    let width = text::REGULAR_26.width(line);
                    assert!(width <= room, "{line:?} is {width} px wide, room for {room}");
                }
            }
        }
    }

    #[test]
    fn a_fixed_action_takes_no_tap() {
        // Rows of 96 px under the strip and the header.
        let hit = |which, row: i32| {
            let mut frame = Frame::hit_test(Point::new(300, 2 + 48 + 96 + row * 96 + 48));
            key(&mut frame, Controls::default(), which);
            frame.hit()
        };
        let pick = |slot| Some(open(Screen::ControlPick(Setting::Bind(slot))));
        assert_eq!([hit(Key::Home, 0), hit(Key::Home, 1)], [None, pick(Slot::HomeHold)]);
        assert_eq!([hit(Key::Power, 0), hit(Key::Power, 1)], [pick(Slot::PowerPress), None]);
        assert_eq!([hit(Key::Next, 0), hit(Key::Next, 1)], [pick(Slot::Press(Button::Next)), pick(Slot::ButtonHold(Button::Next))]);
    }
}
