//! The screens, each composed from `view` components the way `design/build.py`
//! composes the mockups.

mod controls;
mod datetime;
mod display;
mod home;
mod keyboard;
mod library;
pub(crate) mod lookup;
mod menu;
pub mod overlay;
mod power;
mod reader;
#[cfg(test)]
pub(crate) use reader::state as reader_state;
mod stats;
mod statusbar;
mod sync;
mod typography;
mod usb_drive;
mod wifi;

use alloc::{rc::Rc, string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

pub use controls::PAGES as CONTROLS_PAGES;
pub use library::loading;
pub use power::Lock;
pub use stats::{STATS_ROWS, StatsBook};
pub use typography::{PAGES as TYPOGRAPHY_PAGES, Preview};
pub use statusbar::{PAGES as STATUS_BAR_PAGES, add_pages as status_add_pages};

use crate::{
    clock::DateTime,
    controls::Controls,
    cover::Image,
    device::{Display, Power},
    gfx::{Icon, INK, text::{self, Align}},
    light::Light,
    library::Library,
    nav::{Action, Screen, Stub, net::Page as NetPage},
    stats::{Pace, Timestamp, Tracker},
    placeholder as sample,
    fonts,
    reader::{Reader, engine::FontEngine, layout::Settings},
    ruled,
    storage::StorageError,
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, Row},
};

/// What screens show besides placeholders: the open book, the library and
/// home's books.
pub struct Ctx<'a> {
    pub reader: Option<&'a Reader>,
    /// `None` until the library is first opened.
    pub library: Option<Result<&'a Library, &'a StorageError>>,
    /// The library page on screen, with its covers and statuses.
    pub library_page: &'a LibraryPage,
    /// The book the details screen shows.
    pub details: Option<&'a Details>,
    /// The clock, if set.
    pub now: Option<Timestamp>,
    /// The time stepped on the "Date and time" screen, not set yet.
    pub clock_draft: DateTime,
    pub shelf: &'a Shelf,
    /// The firmware's version, `None` until the firmware or sim sets it.
    pub version: Option<&'a str>,
    pub notice: &'a str,
    pub notice_title: &'a str,
    pub ruled: &'a ruled::Settings,
    /// The reading history, once the card gave it.
    pub stats: Option<&'a Tracker>,
    /// Why it isn't there, if loading it failed.
    pub stats_error: Option<StorageError>,
    /// The books on the stats page shown.
    pub stats_books: &'a [StatsBook],
    /// How fast the open book is read, for the status bar's time left.
    pub pace: Option<Pace>,
    pub status_bar: &'a crate::statusbar::Config,
    /// The reader's fonts, once loaded (the typography screens load them).
    pub engine: Option<&'a FontEngine>,
    pub settings: &'a Settings,
    pub families: &'a [fonts::Family],
    /// How the typography panel draws its sample.
    pub preview: Preview,
    /// Whether the reader's page is drawn, or kept from the last frame.
    pub page: Page,
    pub power: Power,
    pub display: Display,
    /// The tap zones and key mapping, for the reader page and Controls.
    pub controls: Controls,
    pub dictionary: &'a crate::nav::lookup::Dictionaries,
    /// The looked-up word, while its panel is up.
    pub lookup: Option<&'a crate::nav::lookup::Lookup>,
    /// The frontlight, for Display's row.
    pub light: Light,
    /// What the lock screen shows, once worked out.
    pub lock: Option<&'a Lock>,
    pub net: &'a crate::nav::net::Net,
}

/// How a screen over the reader's page treats the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Draw,
    /// The target holds the page from the last frame: draw only what goes
    /// over it (the menu, go to). Rasterizing a page is the slow part of a
    /// draw (about 1 s on the device without the glyph cache).
    Kept,
}

/// Home's cover sizes: the current book's, and the recent books'.
pub const COVER_L: (u16, u16) = (230, 345);
pub const COVER_M: (u16, u16) = crate::library::ROW_COVER;
/// The library's: a list row's thumbnail, and a grid tile.
pub const COVER_S: (u16, u16) = crate::library::THUMB;
pub const COVER_GRID: (u16, u16) = crate::library::TILE;

/// How far a book is read, as the library shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    New,
    /// Percent read.
    Reading(u8),
    Done,
}

/// One book on the library page.
#[derive(Clone, Debug)]
pub struct Shown {
    /// The book, an index into the library.
    pub book: u16,
    pub status: Status,
    /// `None` while indexing, or if the book has none.
    pub cover: Option<Rc<Image>>,
}

/// The library page on screen.
#[derive(Clone, Debug, Default)]
pub struct LibraryPage {
    pub page: u16,
    pub books: Vec<Shown>,
    /// The "Indexing" popup is up, over the page.
    pub popup: bool,
}

/// What book details show, read when it opens.
#[derive(Clone, Debug)]
pub struct Details {
    pub book: u16,
    pub title: String,
    pub author: String,
    pub folder: String,
    pub size: u64,
    pub epub: bool,
    pub status: Status,
    pub read_at: Option<Timestamp>,
    pub cover: Option<Rc<Image>>,
}

/// What home shows of the books on the card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shelf {
    /// The book opened last, under Continue reading.
    pub current: Option<Recent>,
    /// The library row: books opened recently, then the library's others
    /// (`Library::home_row`). At most `library::ROW_SLOTS`.
    pub row: Vec<Recent>,
    /// The books shown nowhere on home, for the "+N more" tile; 0: no tile.
    pub more: usize,
    /// What the row says when it has no books.
    pub state: RowState,
}

/// Why home's library row has books, or why not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowState {
    #[default]
    Books,
    /// The card holds no books.
    NoBooks,
    /// The only book is the current one, above the row.
    OnlyCurrent,
    /// No card is inserted.
    NoCard,
    /// The card gave an error.
    CardError,
}

/// A book on home.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: String,
    pub title: String,
    /// 0.0 to 1.0. Only the current book's is read; the row shows none.
    pub progress: f32,
    /// The cover at home's size for this place (big for the current book),
    /// if the book has one.
    pub cover: Option<Rc<Image>>,
}

/// Lays out `screen` on `frame`: draws it, or finds what a tap hits.
pub fn build<D: DrawTarget<Color = Gray4>>(screen: Screen, ctx: &Ctx<'_>, frame: &mut Frame<'_, D>) {
    match screen {
        Screen::Home => home::main(frame, ctx),
        Screen::Files => home::files(frame),
        Screen::UsbDrive(drive) => usb_drive::screen(frame, drive),
        Screen::Settings => settings(frame, ctx.version),
        Screen::About => about(frame, ctx.version),
        Screen::ReaderDefaults => reader_defaults(frame, ctx),
        Screen::Dictionary { page } => lookup::settings(frame, ctx.dictionary, page),
        Screen::StatusBar { page } => statusbar::bar(frame, ctx.status_bar, page),
        Screen::StatusSlot(slot) => statusbar::slot(frame, ctx.status_bar, slot),
        Screen::StatusItem { slot, index } => statusbar::item(frame, ctx.status_bar, slot, index),
        Screen::StatusWidth { slot, index } => statusbar::width(frame, ctx.status_bar, slot, index),
        Screen::StatusAdd { slot, page } => statusbar::add(frame, ctx.status_bar, slot, page),
        Screen::Typography { page, chosen } => typography::panel(frame, ctx.engine, ctx.settings, page, chosen, ctx.preview),
        Screen::Fonts { page } => typography::font_list(frame, ctx.families, ctx.engine.map_or(fonts::BUILTIN, FontEngine::family), page),
        Screen::Stats { page } => stats::screen(frame, ctx, page, ctx.stats_books),
        Screen::StatsGoal => stats::goal(frame, ctx.stats),
        Screen::RuledLines => typography::ruled_lines(frame, ctx.engine, ctx.settings, ctx.ruled),
        Screen::Reader | Screen::Lookup { .. } | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } => match (screen, ctx.reader) {
            (Screen::Lookup { page, .. }, Some(r)) => lookup::panel(frame, r, ctx, page),
            (Screen::ReaderMenu, Some(r)) => menu::menu(frame, r, ctx),
            (Screen::GoTo { mode, value }, Some(r)) => menu::go_to(frame, r, ctx, mode, value),
            (Screen::Toc { page }, Some(r)) => menu::toc(frame, r, page),
            (_, Some(r)) => reader::page(frame, r, ctx),
            (_, None) => notice(frame, s::READER, s::NO_BOOK_OPEN),
        },
        Screen::Library { .. } => library::library(frame, ctx.library, ctx.library_page, None),
        Screen::LibraryPick(pick) => {
            library::library(frame, ctx.library, ctx.library_page, Some(pick));
            library::pick(frame, ctx.library.and_then(Result::ok), pick);
        }
        Screen::Book { .. } => library::details(frame, ctx.details, ctx.now),
        Screen::DeleteBook { .. } => {
            library::details(frame, ctx.details, ctx.now);
            library::delete(frame, ctx.details);
        }
        Screen::Notice => notice(frame, ctx.notice_title, ctx.notice),
        Screen::Power => power::settings(frame, ctx.power),
        Screen::SleepAfter => power::sleep_after(frame, ctx.power),
        Screen::Display => display::settings(frame, ctx.display, ctx.light, ctx.now.and_then(DateTime::from_timestamp)),
        Screen::RefreshEvery => display::refresh_every(frame, ctx.display),
        Screen::DateTime => datetime::screen(frame, ctx.clock_draft),
        Screen::Controls { page } => controls::settings(frame, ctx.controls, page),
        Screen::ControlKey(key) => controls::key(frame, ctx.controls, key),
        Screen::ControlPick(setting) => controls::pick(frame, ctx.controls, setting),
        Screen::Lock => power::lock(frame, ctx.lock),
        Screen::Net(page) => wifi::screen(frame, ctx, page),
        Screen::Stub(stub) => self::stub(frame, stub),
    }
}

/// A message under a header with a back button.
fn notice<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, title: &str, body: &str) {
    strip(frame, false);
    frame.header(title, true);
    frame.empty(Icon::Alert, title, body);
}

/// The system strip. `sample`: the screen shows placeholder data, which the
/// strip's note owns up to. The time is the one at this draw, and blank while
/// the clock is unset: a new minute alone doesn't redraw a menu screen, which
/// would cost a panel update a minute.
fn strip<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, sample: bool) {
    let time = frame.clock().map(datetime::time_text);
    frame.strip(time.as_ref().map_or("", text::Buf::as_str), sample.then_some(s::PREVIEW_BUILD));
}

/// "Kinda 0.1.1", or "Kinda" before the version is set.
fn firmware_line(version: Option<&str>) -> text::Buf<40> {
    let mut line = text::Buf::new();
    // Cut if longer: a crate version is a few characters.
    match version {
        Some(v) => line.write_cut(format_args!("{} {v}", s::KINDA)),
        None => line.write_cut(format_args!("{}", s::KINDA)),
    }
    line
}

/// About's facts, as (label, value) rows. Only what Kinda knows: no battery
/// (the strip shows it), and none of the design's Wi-Fi address and storage
/// until Wi-Fi and a card-size reading exist.
pub(crate) fn about_facts(version: Option<&str>) -> [(&'static str, text::Buf<40>); 2] {
    let mut device = text::Buf::new();
    device.write_cut(format_args!("{}", s::DEVICE_NAME));
    [(s::FIRMWARE, firmware_line(version)), (s::DEVICE, device)]
}

/// About (`13-settings-about.html`): the firmware version and the device.
fn about<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, version: Option<&str>) {
    strip(frame, false);
    frame.header(s::ABOUT, true);
    let [(firmware, version), (device, name)] = about_facts(version);
    frame.facts(&[(firmware, version.as_str()), (device, name.as_str())]);
}

fn open(screen: Screen) -> Action {
    Action::Open(screen)
}

/// A note at the screen's foot (`note(..., foot=True)`), up to 4 lines.
fn foot_note<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, note: &str) {
    // The casts fit: at most 4 lines of 26 px text, and a 620 px column.
    let p = &text::REGULAR_26;
    let lines = p.wrap(note, CONTENT_WIDTH as i32, 4).count() as i32;
    let area = frame.take_bottom((lines * p.line_height() + 32) as u32);
    let mut y = area.top_left.y + 16;
    for line in p.wrap(note, CONTENT_WIDTH as i32, 4) {
        frame.text(p, line, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
        y += p.line_height();
    }
}

/// Settings home: one row per group (`13-settings.html`). About's summary is
/// the real version; the others are still placeholders.
fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, version: Option<&str>) {
    strip(frame, true);
    frame.header(s::SETTINGS, true);
    let groups = [
        (s::DISPLAY, open(Screen::Display)),
        (s::READER_DEFAULTS, open(Screen::ReaderDefaults)),
        (s::CONTROLS, open(Screen::Controls { page: 0 })),
        (s::POWER, open(Screen::Power)),
        (s::WIFI, open(Screen::Net(NetPage::Wifi { page: 0 }))),
        (s::FONTS, open(Screen::Stub(Stub::Fonts))),
        (s::FILE_TRANSFER, open(Screen::Stub(Stub::FileTransfer))),
        (s::ABOUT, open(Screen::About)),
    ];
    let firmware = firmware_line(version);
    let [display, reader, controls, power, wifi, fonts, transfer] = sample::SETTINGS_SUMMARIES;
    let summaries = [display, reader, controls, power, wifi, fonts, transfer, firmware.as_str()];
    let rows = core::array::from_fn::<_, 8, _>(|i| Row::link(groups[i].0, groups[i].1).sub(summaries[i]));
    frame.rows(&rows);
}

/// Reader defaults. The design opens the typography panel here; until the
/// reader menu exists (M2) it also leads to the status bar settings. The
/// dictionary and sync are here because the main list is full.
fn reader_defaults<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, ctx: &Ctx<'_>) {
    strip(frame, false);
    frame.header(s::READER_DEFAULTS, true);
    frame.rows(&[
        Row::link(s::TYPOGRAPHY, open(Screen::typography(0))),
        Row::link(s::STATUS_BAR, open(Screen::StatusBar { page: 0 })),
        Row::link(s::DICTIONARY, open(Screen::Dictionary { page: 0 })).long_value(lookup::dictionary_name(ctx.dictionary)),
        Row::link(s::SYNC, open(Screen::Net(NetPage::Sync))).long_value(ctx.net.account().map_or(s::SYNC_OFF, |a| a.user.as_str())),
    ]);
}

/// A screen still to come: its title, what it will do, and that it's coming.
fn stub<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stub: Stub) {
    let (title, icon, body) = stub_text(stub);
    strip(frame, false);
    frame.header(title, true);
    frame.empty(icon, s::COMING_SOON, body);
}

/// A stub's header title, icon and text.
fn stub_text(stub: Stub) -> (&'static str, Icon, &'static str) {
    match stub {
        Stub::FileBrowser => (s::FILE_BROWSER, Icon::Folder, s::STUB_FILE_BROWSER),
        Stub::FileTransfer => (s::FILE_TRANSFER, Icon::Transfer, s::STUB_FILE_TRANSFER),
        Stub::TypographyOption => (s::TYPOGRAPHY, Icon::Type, s::STUB_TYPOGRAPHY_OPTION),
        Stub::Fonts => (s::FONTS, Icon::Font, s::STUB_FONTS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{EMPTY_LINES, EMPTY_WIDTH};

    #[test]
    fn every_stub_text_fits_its_screen() {
        let all = [
            Stub::FileBrowser,
            Stub::FileTransfer,
            Stub::TypographyOption,
            Stub::Fonts,
        ];
        // The empty state's body font (`Frame::empty`).
        let p = &text::REGULAR_30;
        for stub in all {
            let (_, _, body) = stub_text(stub);
            let lines: alloc::vec::Vec<&str> = p.wrap(body, EMPTY_WIDTH as i32, usize::MAX).collect();
            assert!(lines.len() <= EMPTY_LINES, "{stub:?}: {lines:?}");
            assert!(lines.iter().all(|l| p.width(l) <= EMPTY_WIDTH as i32), "{stub:?}: {lines:?}");
        }
        // Why the stats can't show, and the USB drive's states, are empty states too.
        for body in [s::STATS_TOO_BIG, s::NO_CLOCK_STATS].into_iter().chain(usb_drive::BODIES) {
            let lines = p.wrap(body, EMPTY_WIDTH as i32, usize::MAX).count();
            assert!(lines <= EMPTY_LINES, "{body:?} takes {lines} lines");
        }
    }
}
