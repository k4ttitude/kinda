//! Controls settings (`13-settings-controls.html`): the reader's touch
//! areas, what each button does when pressed and when held, what holding HOME
//! does and what a short press of POWER does. Touch areas bind navigation
//! only; the keys bind any command.
//!
//! Navigation works in the reader only: lists and go to keep their fixed
//! keys (design: "Lists have no focus cursor: PREV, NEXT and the volume keys
//! page them"). Home, the frontlight and sleep work on every screen.

use embedded_graphics::{prelude::*, primitives::Rectangle};
use serde::{Deserialize, Serialize};

use crate::{Key, input::KeySet};

/// What an input can be set to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    PrevPage,
    NextPage,
    PrevChapter,
    NextChapter,
    Nothing,
    /// Go home, as a HOME press does.
    Home,
    /// Open the reader menu, or close it when it's open.
    ReaderMenu,
    /// Open the frontlight pull-down.
    Frontlight,
    /// The lock screen, then off, as holding POWER does.
    Sleep,
}

impl Command {
    /// What a touch area offers, in picker order.
    pub const NAVIGATION: [Command; 5] = [Command::PrevPage, Command::NextPage, Command::PrevChapter, Command::NextChapter, Command::Nothing];
    /// What a button offers: navigation, then the others. A dictionary
    /// lookup can join these later.
    pub const ALL: [Command; 9] = [
        Command::PrevPage,
        Command::NextPage,
        Command::PrevChapter,
        Command::NextChapter,
        Command::Nothing,
        Command::Home,
        Command::ReaderMenu,
        Command::Frontlight,
        Command::Sleep,
    ];

    /// Whether this does something off the reader: Home, the frontlight
    /// and sleep. Navigation and the menu work in the reader only.
    #[must_use]
    pub const fn works_anywhere(self) -> bool {
        match self {
            Command::Home | Command::Frontlight | Command::Sleep => true,
            Command::PrevPage | Command::NextPage | Command::PrevChapter | Command::NextChapter | Command::Nothing | Command::ReaderMenu => false,
        }
    }

    /// Whether a touch area may do this.
    #[must_use]
    pub const fn is_navigation(self) -> bool {
        match self {
            Command::PrevPage | Command::NextPage | Command::PrevChapter | Command::NextChapter | Command::Nothing => true,
            Command::Home | Command::ReaderMenu | Command::Frontlight | Command::Sleep => false,
        }
    }
}

/// How the reader page splits into touch areas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Layout {
    /// Left, middle and right thirds; a middle tap opens the reader menu.
    #[default]
    Three,
    /// Left and right halves. The menu opens with a swipe up from the bottom.
    Two,
}

/// The choices of "Layout", in picker order.
pub const LAYOUTS: [Layout; 2] = [Layout::Three, Layout::Two];

/// A touch area of the reader page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Left,
    /// Only in the three-area layout. Its tap always opens the menu.
    Middle,
    Right,
}

/// An area whose tap is set by the user: the middle's isn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// The buttons whose press and hold the user sets. HOME's press and POWER's
/// hold are fixed, so `Slot` has their other halves on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Prev,
    Next,
    VolumeUp,
    VolumeDown,
    Boot,
}

impl Button {
    pub const ALL: [Button; 5] = [Button::Prev, Button::Next, Button::VolumeUp, Button::VolumeDown, Button::Boot];

    /// The button behind `key`, if it's one the user sets.
    #[must_use]
    pub const fn of(key: Key) -> Option<Self> {
        match key {
            Key::Prev => Some(Self::Prev),
            Key::Next => Some(Self::Next),
            Key::VolumeUp => Some(Self::VolumeUp),
            Key::VolumeDown => Some(Self::VolumeDown),
            Key::Boot => Some(Self::Boot),
            Key::Home | Key::Power => None,
        }
    }

    const fn key(self) -> Key {
        match self {
            Button::Prev => Key::Prev,
            Button::Next => Key::Next,
            Button::VolumeUp => Key::VolumeUp,
            Button::VolumeDown => Key::VolumeDown,
            Button::Boot => Key::Boot,
        }
    }
}

/// One command the user sets: an input and how it's used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Tap(Side),
    Hold(Area),
    Press(Button),
    ButtonHold(Button),
    HomeHold,
    PowerPress,
}

impl Slot {
    /// Every slot: with the layout, all a `Controls` holds.
    pub const ALL: [Slot; 17] = [
        Slot::Tap(Side::Left),
        Slot::Tap(Side::Right),
        Slot::Hold(Area::Left),
        Slot::Hold(Area::Middle),
        Slot::Hold(Area::Right),
        Slot::Press(Button::Prev),
        Slot::Press(Button::Next),
        Slot::Press(Button::VolumeUp),
        Slot::Press(Button::VolumeDown),
        Slot::Press(Button::Boot),
        Slot::ButtonHold(Button::Prev),
        Slot::ButtonHold(Button::Next),
        Slot::ButtonHold(Button::VolumeUp),
        Slot::ButtonHold(Button::VolumeDown),
        Slot::ButtonHold(Button::Boot),
        Slot::HomeHold,
        Slot::PowerPress,
    ];

    /// The commands this slot offers: touch areas navigation only.
    #[must_use]
    pub const fn choices(self) -> &'static [Command] {
        match self {
            Slot::Tap(_) | Slot::Hold(_) => &Command::NAVIGATION,
            Slot::Press(_) | Slot::ButtonHold(_) | Slot::HomeHold | Slot::PowerPress => &Command::ALL,
        }
    }
}

/// One row of the Controls screen, which opens its own picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Layout,
    Bind(Slot),
}

/// What the user set. Saved in `device.json`, one field per command, so a
/// bad value (a typo, a command from newer firmware) costs only that field
/// (see `device::lenient`). Fields from earlier builds are ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub layout: Layout,
    pub left_tap: Command,
    pub left_hold: Command,
    pub middle_hold: Command,
    pub right_tap: Command,
    pub right_hold: Command,
    pub prev_press: Command,
    pub prev_hold: Command,
    pub next_press: Command,
    pub next_hold: Command,
    pub volume_up_press: Command,
    pub volume_up_hold: Command,
    pub volume_down_press: Command,
    pub volume_down_hold: Command,
    pub boot_press: Command,
    pub boot_hold: Command,
    pub home_hold: Command,
    pub power_press: Command,
}

impl Default for Controls {
    /// What the inputs did before Controls existed. Button holds stay
    /// Nothing: a button with a hold acts when released, not when pressed,
    /// so page turns would feel slower (`input::Gestures`). POWER's press
    /// stays Nothing: a brush against the key would run it.
    fn default() -> Self {
        Self {
            layout: Layout::Three,
            left_tap: Command::PrevPage,
            left_hold: Command::Nothing,
            middle_hold: Command::Nothing,
            right_tap: Command::NextPage,
            right_hold: Command::Nothing,
            prev_press: Command::PrevPage,
            prev_hold: Command::Nothing,
            next_press: Command::NextPage,
            next_hold: Command::Nothing,
            volume_up_press: Command::PrevPage,
            volume_up_hold: Command::Nothing,
            volume_down_press: Command::NextPage,
            volume_down_hold: Command::Nothing,
            boot_press: Command::Nothing,
            boot_hold: Command::Nothing,
            home_hold: Command::Frontlight,
            power_press: Command::Nothing,
        }
    }
}

impl Controls {
    /// The command in `slot`.
    #[must_use]
    pub const fn get(&self, slot: Slot) -> Command {
        match slot {
            Slot::Tap(Side::Left) => self.left_tap,
            Slot::Tap(Side::Right) => self.right_tap,
            Slot::Hold(Area::Left) => self.left_hold,
            Slot::Hold(Area::Middle) => self.middle_hold,
            Slot::Hold(Area::Right) => self.right_hold,
            Slot::Press(Button::Prev) => self.prev_press,
            Slot::Press(Button::Next) => self.next_press,
            Slot::Press(Button::VolumeUp) => self.volume_up_press,
            Slot::Press(Button::VolumeDown) => self.volume_down_press,
            Slot::Press(Button::Boot) => self.boot_press,
            Slot::ButtonHold(Button::Prev) => self.prev_hold,
            Slot::ButtonHold(Button::Next) => self.next_hold,
            Slot::ButtonHold(Button::VolumeUp) => self.volume_up_hold,
            Slot::ButtonHold(Button::VolumeDown) => self.volume_down_hold,
            Slot::ButtonHold(Button::Boot) => self.boot_hold,
            Slot::HomeHold => self.home_hold,
            Slot::PowerPress => self.power_press,
        }
    }

    /// These controls with `slot` doing `command`.
    #[must_use]
    pub fn with(mut self, slot: Slot, command: Command) -> Self {
        let field = match slot {
            Slot::Tap(Side::Left) => &mut self.left_tap,
            Slot::Tap(Side::Right) => &mut self.right_tap,
            Slot::Hold(Area::Left) => &mut self.left_hold,
            Slot::Hold(Area::Middle) => &mut self.middle_hold,
            Slot::Hold(Area::Right) => &mut self.right_hold,
            Slot::Press(Button::Prev) => &mut self.prev_press,
            Slot::Press(Button::Next) => &mut self.next_press,
            Slot::Press(Button::VolumeUp) => &mut self.volume_up_press,
            Slot::Press(Button::VolumeDown) => &mut self.volume_down_press,
            Slot::Press(Button::Boot) => &mut self.boot_press,
            Slot::ButtonHold(Button::Prev) => &mut self.prev_hold,
            Slot::ButtonHold(Button::Next) => &mut self.next_hold,
            Slot::ButtonHold(Button::VolumeUp) => &mut self.volume_up_hold,
            Slot::ButtonHold(Button::VolumeDown) => &mut self.volume_down_hold,
            Slot::ButtonHold(Button::Boot) => &mut self.boot_hold,
            Slot::HomeHold => &mut self.home_hold,
            Slot::PowerPress => &mut self.power_press,
        };
        *field = command;
        self
    }

    /// A touch area set to something only buttons offer (a hand-edited
    /// file) takes its default.
    #[must_use]
    pub fn clamped(self) -> Self {
        let slots = [Slot::Tap(Side::Left), Slot::Tap(Side::Right), Slot::Hold(Area::Left), Slot::Hold(Area::Middle), Slot::Hold(Area::Right)];
        slots.into_iter().fold(self, |c, slot| if c.get(slot).is_navigation() { c } else { c.with(slot, Controls::default().get(slot)) })
    }

    /// What a press of `key` does, if the user sets it: the buttons and POWER.
    #[must_use]
    pub const fn press(&self, key: Key) -> Option<Command> {
        match (key, Button::of(key)) {
            (Key::Power, _) => Some(self.power_press),
            (_, Some(button)) => Some(self.get(Slot::Press(button))),
            (_, None) => None,
        }
    }

    /// What holding `key` does, if the user sets it: the buttons and HOME.
    #[must_use]
    pub const fn hold(&self, key: Key) -> Option<Command> {
        match (key, Button::of(key)) {
            (Key::Home, _) => Some(self.home_hold),
            (_, Some(button)) => Some(self.get(Slot::ButtonHold(button))),
            (_, None) => None,
        }
    }

    /// The buttons with a hold set: they act on release so a hold isn't
    /// also a press. The others act the moment they go down.
    #[must_use]
    pub fn hold_keys(&self) -> KeySet {
        Button::ALL.into_iter().filter(|&b| self.get(Slot::ButtonHold(b)) != Command::Nothing).fold(KeySet::EMPTY, |set, b| set.with(b.key()))
    }

    /// What a tap on `area` does: the middle's opens the menu.
    #[must_use]
    pub const fn tap(&self, area: Area) -> TapCommand {
        match area {
            Area::Left => TapCommand::Run(self.left_tap),
            Area::Middle => TapCommand::Menu,
            Area::Right => TapCommand::Run(self.right_tap),
        }
    }
}

/// What a tap on a touch area does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapCommand {
    Run(Command),
    Menu,
}

impl Layout {
    /// The touch areas over a screen of `size`, in order from the left.
    /// Together they cover it without overlap; the Controls diagram draws
    /// the same areas, scaled.
    pub fn zones(self, size: Size) -> impl Iterator<Item = (Rectangle, Area)> {
        let areas: &'static [Area] = match self {
            Layout::Three => &[Area::Left, Area::Middle, Area::Right],
            Layout::Two => &[Area::Left, Area::Right],
        };
        // Fits: two or three areas.
        let count = areas.len() as u32;
        let part = size.width / count;
        areas.iter().zip(0..count).map(move |(&area, i)| {
            // The last area takes the remainder, so the areas cover the width.
            let width = if i + 1 == count { size.width - i * part } else { part };
            // Fits: i * part is at most the screen width (684 px).
            (Rectangle::new(Point::new((i * part) as i32, 0), Size::new(width, size.height)), area)
        })
    }

    /// The area at `point` on a screen of `size`.
    #[must_use]
    pub fn area_at(self, size: Size, point: Point) -> Option<Area> {
        self.zones(size).find(|(r, _)| r.contains(point)).map(|(_, area)| area)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;
    use crate::SCREEN_SIZE;

    #[test]
    fn all_slots_cover_every_command_of_the_controls() {
        // Each slot once.
        for (i, a) in Slot::ALL.iter().enumerate() {
            assert!(Slot::ALL.iter().skip(i + 1).all(|b| a != b), "{a:?} twice");
        }
        // Changing every slot changes every field but the layout, so a
        // field added to `Controls` without a slot fails here.
        let changed = Slot::ALL.iter().fold(Controls::default(), |c, &slot| {
            let default = c.get(slot);
            c.with(slot, *slot.choices().iter().find(|&&choice| choice != default).expect("two choices"))
        });
        let (before, after) = (serde_json::to_value(Controls::default()).unwrap(), serde_json::to_value(changed).unwrap());
        let (before, after) = (before.as_object().unwrap(), after.as_object().unwrap());
        assert_eq!(before.len(), Slot::ALL.len() + 1);
        for (key, value) in before {
            assert_eq!(after.get(key) == Some(value), key == "layout", "{key}");
        }
    }

    #[test]
    fn the_defaults_are_what_the_inputs_did_before() {
        let c = Controls::default();
        let presses = [Key::Prev, Key::Next, Key::VolumeUp, Key::VolumeDown, Key::Boot].map(|k| c.press(k));
        assert_eq!(presses, [Some(Command::PrevPage), Some(Command::NextPage), Some(Command::PrevPage), Some(Command::NextPage), Some(Command::Nothing)]);
        assert_eq!(c.hold(Key::Home), Some(Command::Frontlight));
        assert_eq!(c.press(Key::Power), Some(Command::Nothing));
        assert_eq!(c.hold_keys(), KeySet::EMPTY, "page keys act on the way down");
        assert_eq!((c.tap(Area::Left), c.tap(Area::Middle), c.tap(Area::Right)), (TapCommand::Run(Command::PrevPage), TapCommand::Menu, TapCommand::Run(Command::NextPage)));
        assert_eq!(c.layout, Layout::Three);
    }

    #[test]
    fn with_changes_only_its_slot() {
        let slots = [
            Slot::Tap(Side::Left),
            Slot::Tap(Side::Right),
            Slot::Hold(Area::Left),
            Slot::Hold(Area::Middle),
            Slot::Hold(Area::Right),
            Slot::HomeHold,
            Slot::PowerPress,
        ]
        .into_iter()
        .chain(Button::ALL.into_iter().flat_map(|b| [Slot::Press(b), Slot::ButtonHold(b)]))
        .collect::<Vec<_>>();
        assert_eq!(slots.len(), Slot::ALL.len());
        for &slot in &slots {
            let changed = Controls::default().with(slot, Command::Sleep);
            assert_eq!(changed.get(slot), Command::Sleep);
            for &other in slots.iter().filter(|&&o| o != slot) {
                assert_eq!(changed.get(other), Controls::default().get(other), "{slot:?} changed {other:?}");
            }
        }
    }

    #[test]
    fn touch_areas_offer_navigation_only_and_clamp_others() {
        assert!(Slot::Tap(Side::Left).choices().iter().all(|c| c.is_navigation()));
        assert!(Slot::Hold(Area::Middle).choices().iter().all(|c| c.is_navigation()));
        assert_eq!(Slot::Press(Button::Boot).choices(), &Command::ALL);
        assert_eq!(Slot::PowerPress.choices(), &Command::ALL);
        let odd = Controls::default().with(Slot::Tap(Side::Left), Command::Sleep).with(Slot::Hold(Area::Middle), Command::Home).with(Slot::Press(Button::Prev), Command::Home);
        let clamped = odd.clamped();
        assert_eq!((clamped.left_tap, clamped.middle_hold), (Command::PrevPage, Command::Nothing));
        assert_eq!(clamped.prev_press, Command::Home, "buttons keep any command");
    }

    #[test]
    fn only_buttons_with_a_hold_wait_for_release() {
        let c = Controls::default().with(Slot::ButtonHold(Button::Next), Command::NextChapter).with(Slot::ButtonHold(Button::Boot), Command::Sleep);
        let keys = c.hold_keys();
        assert!(keys.contains(Key::Next) && keys.contains(Key::Boot));
        assert!(!keys.contains(Key::Prev) && !keys.contains(Key::VolumeUp));
        assert_eq!(c.hold(Key::Power), None);
        assert_eq!(c.press(Key::Home), None);
    }

    fn zones(layout: Layout, size: Size) -> Vec<(Rectangle, Area)> {
        layout.zones(size).collect()
    }

    #[test]
    fn layouts_cover_the_screen_without_overlap() {
        let (w, h) = (SCREEN_SIZE.width as i32, SCREEN_SIZE.height as i32);
        let three = Layout::Three;
        assert_eq!(three.area_at(SCREEN_SIZE, Point::new(0, 0)), Some(Area::Left));
        assert_eq!(three.area_at(SCREEN_SIZE, Point::new(w / 3 - 1, h - 1)), Some(Area::Left));
        assert_eq!(three.area_at(SCREEN_SIZE, Point::new(w / 2, h / 2)), Some(Area::Middle));
        assert_eq!(three.area_at(SCREEN_SIZE, Point::new(w - 1, h - 1)), Some(Area::Right));
        let two = Layout::Two;
        assert_eq!(two.area_at(SCREEN_SIZE, Point::new(w / 2 - 1, 0)), Some(Area::Left));
        assert_eq!(two.area_at(SCREEN_SIZE, Point::new(w / 2, 0)), Some(Area::Right));
        assert_eq!(zones(two, SCREEN_SIZE).iter().map(|&(_, a)| a).collect::<Vec<_>>(), [Area::Left, Area::Right]);
        assert_eq!(two.area_at(SCREEN_SIZE, Point::new(w, 0)), None, "off the screen");
        // Every column is in exactly one area, so no tap is lost or doubled.
        for layout in LAYOUTS {
            for size in [SCREEN_SIZE, Size::new(300, 300), Size::new(10, 4)] {
                let zones = zones(layout, size);
                let area: u32 = zones.iter().map(|(r, _)| r.size.width * r.size.height).sum();
                assert_eq!(area, size.width * size.height, "{layout:?} {size:?}");
                for x in 0..size.width as i32 {
                    assert_eq!(zones.iter().filter(|(r, _)| r.contains(Point::new(x, 0))).count(), 1, "{layout:?} {size:?} x {x}");
                }
            }
        }
    }
}
