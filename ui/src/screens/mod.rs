//! The screens, each composed from `view` components the way `design/build.py`
//! composes the mockups.

mod home;
mod statusbar;

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use crate::{
    gfx::Icon,
    nav::{Action, Screen, Stub},
    placeholder as sample, strings as s,
    view::{Frame, Row},
};

/// Lays out `screen` on `frame`: draws it, or finds what a tap hits.
pub fn build<D: DrawTarget<Color = Gray4>>(screen: Screen, frame: &mut Frame<'_, D>) {
    match screen {
        Screen::Home { page: 0 } => home::main(frame),
        Screen::Home { .. } => home::more(frame),
        Screen::Settings => settings(frame),
        Screen::ReaderDefaults => reader_defaults(frame),
        Screen::StatusBar { page } => statusbar::build(frame, page),
        Screen::Stub(stub) => self::stub(frame, stub),
    }
}

/// The system strip. `sample`: the screen shows placeholder data.
fn strip<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, sample: bool) {
    frame.strip(sample::TIME, sample::WIFI, sample::BATTERY, sample.then_some(s::SAMPLE_DATA));
}

fn open(screen: Screen) -> Action {
    Action::Open(screen)
}

/// Settings home: one row per group (`13-settings.html`).
fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    strip(frame, true);
    frame.header(s::SETTINGS, true);
    let groups = [
        (s::DISPLAY, open(Screen::Stub(Stub::Display))),
        (s::READER_DEFAULTS, open(Screen::ReaderDefaults)),
        (s::CONTROLS, open(Screen::Stub(Stub::Controls))),
        (s::POWER, open(Screen::Stub(Stub::Power))),
        (s::WIFI, open(Screen::Stub(Stub::WiFi))),
        (s::FONTS, open(Screen::Stub(Stub::Fonts))),
        (s::FILE_TRANSFER, open(Screen::Stub(Stub::FileTransfer))),
        (s::ABOUT, open(Screen::Stub(Stub::About))),
    ];
    let rows = core::array::from_fn::<_, 8, _>(|i| Row::link(groups[i].0, groups[i].1).sub(sample::SETTINGS_SUMMARIES[i]));
    frame.rows(&rows);
}

/// Reader defaults. The design opens the typography panel here; until the
/// reader menu exists (M2) it also leads to the status bar settings.
fn reader_defaults<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    strip(frame, false);
    frame.header(s::READER_DEFAULTS, true);
    frame.rows(&[
        Row::link(s::TYPOGRAPHY, open(Screen::Stub(Stub::Typography))),
        Row::link(s::STATUS_BAR, open(Screen::StatusBar { page: 0 })),
    ]);
}

/// A screen a later milestone builds: its title, and when it comes.
fn stub<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stub: Stub) {
    let (title, icon, body) = match stub {
        Stub::Reader => (s::READER, Icon::Book, s::STUB_READER),
        Stub::Library => (s::LIBRARY, Icon::Book, s::STUB_LIBRARY),
        Stub::Stats => (s::READING_STATS, Icon::Stats, s::STUB_STATS),
        Stub::FileBrowser => (s::FILE_BROWSER, Icon::Folder, s::STUB_FILE_BROWSER),
        Stub::FileTransfer => (s::FILE_TRANSFER, Icon::Transfer, s::STUB_FILE_TRANSFER),
        Stub::Display => (s::DISPLAY, Icon::Sun, s::STUB_DISPLAY),
        Stub::Typography => (s::TYPOGRAPHY, Icon::Type, s::STUB_TYPOGRAPHY),
        Stub::Controls => (s::CONTROLS, Icon::Gear, s::STUB_CONTROLS),
        Stub::Power => (s::POWER, Icon::Battery, s::STUB_POWER),
        Stub::WiFi => (s::WIFI, Icon::Wifi, s::STUB_WIFI),
        Stub::Fonts => (s::FONTS, Icon::Font, s::STUB_FONTS),
        Stub::About => (s::ABOUT, Icon::Gear, s::STUB_ABOUT),
        Stub::StatusBarOption => (s::STATUS_BAR, Icon::Statusbar, s::STUB_STATUS_BAR_OPTION),
    };
    strip(frame, false);
    frame.header(title, true);
    frame.empty(icon, s::NOT_BUILT, body);
}
