//! Controls settings (`13-settings-controls.html`), on three pages: the
//! touch areas with their diagram, then the buttons. Each row is a "Value >"
//! row that opens a check-mark picker (`13-settings-key.html`, design rule
//! 8b), which lists only what that input may do.

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{foot_note, open, strip};
use crate::{
    SCREEN_SIZE,
    controls::{Area, Button, Command, Controls, LAYOUTS, Layout, Setting, Side, Slot, TapCommand},
    nav::{Action, Screen},
    strings as s,
    view::{Frame, Row},
};

/// The Controls screen's pages.
pub const PAGES: u8 = 3;

/// The rows of the buttons' two pages.
const BUTTON_ROWS: [&[Setting]; 2] = [
    &[
        Setting::Bind(Slot::Press(Button::Prev)),
        Setting::Bind(Slot::ButtonHold(Button::Prev)),
        Setting::Bind(Slot::Press(Button::Next)),
        Setting::Bind(Slot::ButtonHold(Button::Next)),
        Setting::Bind(Slot::Press(Button::VolumeUp)),
        Setting::Bind(Slot::ButtonHold(Button::VolumeUp)),
        Setting::Bind(Slot::Press(Button::VolumeDown)),
        Setting::Bind(Slot::ButtonHold(Button::VolumeDown)),
    ],
    &[
        Setting::Bind(Slot::Press(Button::Boot)),
        Setting::Bind(Slot::ButtonHold(Button::Boot)),
        Setting::Bind(Slot::HomeHold),
        Setting::Bind(Slot::PowerPress),
    ],
];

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
    frame.pager(u16::from(page), u16::from(PAGES));
    if page == 0 {
        frame.group(s::TOUCH_AREAS, None);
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
        frame.group(s::BUTTONS, None);
        let rows = BUTTON_ROWS.get(usize::from(page - 1)).copied().unwrap_or(&[]);
        setting_rows(frame, &controls, rows);
        foot_note(frame, s::HOLD_NOTE);
    }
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
    use super::*;

    /// Every row and picker label fits the screen at once: a page's rows
    /// plus its foot note and pager stay above the bottom.
    #[test]
    fn every_page_and_picker_fits() {
        use crate::view::NullTarget;
        for layout in [Layout::Three, Layout::Two] {
            let controls = Controls { layout, ..Controls::default() };
            for page in 0..PAGES {
                let mut target = NullTarget;
                let mut frame = Frame::draw(&mut target);
                settings(&mut frame, controls, page);
                assert!(frame.rest().size.height > 0, "{layout:?} page {page} overflows");
            }
        }
        let settings_all = area_rows(Layout::Three).iter().chain(BUTTON_ROWS.iter().flat_map(|r| r.iter()));
        for &setting in settings_all {
            let mut target = NullTarget;
            let mut frame = Frame::draw(&mut target);
            pick(&mut frame, Controls::default(), setting);
            assert!(frame.rest().size.height > 0, "{setting:?} picker overflows");
        }
    }

    #[test]
    fn the_rows_cover_every_slot_once() {
        let slots: alloc::vec::Vec<Slot> = area_rows(Layout::Three)
            .iter()
            .chain(BUTTON_ROWS.iter().flat_map(|r| r.iter()))
            .filter_map(|&s| match s {
                Setting::Bind(slot) => Some(slot),
                Setting::Layout => None,
            })
            .collect();
        assert_eq!(slots.len(), Slot::ALL.len());
        for (i, slot) in slots.iter().enumerate() {
            assert!(!slots[i + 1..].contains(slot), "{slot:?} twice");
        }
        assert!(!area_rows(Layout::Two).contains(&Setting::Bind(Slot::Hold(Area::Middle))), "no middle area in two");
    }
}
