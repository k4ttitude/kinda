//! The screens, each composed from `view` components the way `design/build.py`
//! composes the mockups.

mod display;
mod home;
mod library;
mod menu;
pub mod overlay;
mod power;
mod reader;
mod statusbar;
mod typography;

use alloc::{rc::Rc, string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

pub use power::Lock;

use crate::{
    cover::Image,
    device::{Display, Power},
    gfx::{Icon, INK, text::{self, Align}},
    light::Light,
    library::Library,
    nav::{Action, Screen, Stub},
    stats::Timestamp,
    placeholder as sample,
    fonts,
    reader::{Reader, engine::FontEngine, layout::Settings},
    ruled,
    storage::StorageError,
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, Row},
};

/// What screens show besides placeholders: the open book, the library and
/// the recent books.
pub struct Ctx<'a> {
    pub reader: Option<&'a Reader>,
    /// `None` until the library is first opened.
    pub library: Option<Result<&'a Library, &'a StorageError>>,
    /// The library page on screen, with its covers and statuses.
    pub library_page: &'a LibraryPage,
    /// The book the details screen shows.
    pub details: Option<&'a Details>,
    /// The clock, if set, for "Last read".
    pub now: Option<Timestamp>,
    pub recent: &'a [Recent],
    pub notice: &'a str,
    pub notice_title: &'a str,
    pub ruled: &'a ruled::Settings,
    /// The reader's fonts, once loaded (the typography screens load them).
    pub engine: Option<&'a FontEngine>,
    pub settings: &'a Settings,
    pub families: &'a [fonts::Family],
    /// Whether the reader's page is drawn, or kept from the last frame.
    pub page: Page,
    pub power: Power,
    pub display: Display,
    /// The frontlight, for Display's row.
    pub light: Light,
    /// What the lock screen shows, once worked out.
    pub lock: Option<&'a Lock>,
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
pub const COVER_M: (u16, u16) = (104, 156);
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

/// A recently opened book, for home.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: String,
    pub title: String,
    /// 0.0 to 1.0.
    pub progress: f32,
    /// The cover at home's size for this place (big for the current book),
    /// if the book has one.
    pub cover: Option<Rc<Image>>,
}

/// Lays out `screen` on `frame`: draws it, or finds what a tap hits.
pub fn build<D: DrawTarget<Color = Gray4>>(screen: Screen, ctx: &Ctx<'_>, frame: &mut Frame<'_, D>) {
    match screen {
        Screen::Home { page: 0 } => home::main(frame, ctx.recent),
        Screen::Home { .. } => home::more(frame),
        Screen::Settings => settings(frame),
        Screen::ReaderDefaults => reader_defaults(frame),
        Screen::StatusBar { page } => statusbar::build(frame, page),
        Screen::Typography { page } => typography::panel(frame, ctx.engine, ctx.settings, page),
        Screen::Fonts { page } => typography::font_list(frame, ctx.families, ctx.engine.map_or(fonts::BUILTIN, FontEngine::family), page),
        Screen::Step(which) => typography::stepper(frame, ctx.engine, ctx.settings, which),
        Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } => match (screen, ctx.reader) {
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
        Screen::Display => display::settings(frame, ctx.display, ctx.light),
        Screen::RefreshEvery => display::refresh_every(frame, ctx.display),
        Screen::Lock => power::lock(frame, ctx.lock),
        Screen::Stub(stub) => self::stub(frame, stub),
    }
}

/// A message under a header with a back button.
fn notice<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, title: &str, body: &str) {
    strip(frame, false);
    frame.header(title, true);
    frame.empty(Icon::Alert, title, body);
}

/// The system strip. `sample`: the screen shows placeholder data.
fn strip<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, sample: bool) {
    frame.strip(sample::TIME, sample::WIFI, sample.then_some(s::SAMPLE_DATA));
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

/// Settings home: one row per group (`13-settings.html`).
fn settings<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    strip(frame, true);
    frame.header(s::SETTINGS, true);
    let groups = [
        (s::DISPLAY, open(Screen::Display)),
        (s::READER_DEFAULTS, open(Screen::ReaderDefaults)),
        (s::CONTROLS, open(Screen::Stub(Stub::Controls))),
        (s::POWER, open(Screen::Power)),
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
        Row::link(s::TYPOGRAPHY, open(Screen::Typography { page: 0 })),
        Row::link(s::STATUS_BAR, open(Screen::StatusBar { page: 0 })),
    ]);
}

/// A screen a later milestone builds: its title, and when it comes.
fn stub<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, stub: Stub) {
    let (title, icon, body) = match stub {
        Stub::Stats => (s::READING_STATS, Icon::Stats, s::STUB_STATS),
        Stub::FileBrowser => (s::FILE_BROWSER, Icon::Folder, s::STUB_FILE_BROWSER),
        Stub::FileTransfer => (s::FILE_TRANSFER, Icon::Transfer, s::STUB_FILE_TRANSFER),
        Stub::TypographyOption => (s::TYPOGRAPHY, Icon::Type, s::STUB_TYPOGRAPHY_OPTION),
        Stub::Controls => (s::CONTROLS, Icon::Gear, s::STUB_CONTROLS),
        Stub::WiFi => (s::WIFI, Icon::Wifi, s::STUB_WIFI),
        Stub::Fonts => (s::FONTS, Icon::Font, s::STUB_FONTS),
        Stub::About => (s::ABOUT, Icon::Gear, s::STUB_ABOUT),
        Stub::StatusBarOption => (s::STATUS_BAR, Icon::Statusbar, s::STUB_STATUS_BAR_OPTION),
        Stub::RuledLines => (s::RULED_LINES, Icon::Ruled, s::STUB_RULED_LINES),
    };
    strip(frame, false);
    frame.header(title, true);
    frame.empty(icon, s::NOT_BUILT, body);
}
