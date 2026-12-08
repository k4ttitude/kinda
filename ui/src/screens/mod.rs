//! The screens, each composed from `view` components the way `design/build.py`
//! composes the mockups.

mod home;
mod menu;
pub mod overlay;
mod reader;
mod statusbar;
mod typography;

use alloc::string::String;

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use crate::{
    gfx::Icon,
    nav::{Action, LIBRARY_ROWS, Screen, Stub},
    placeholder as sample,
    fonts,
    reader::{Reader, engine::FontEngine, layout::Settings},
    ruled,
    storage::{self, StorageError},
    strings as s,
    view::{Frame, Row},
};

/// What screens show besides placeholders: the open book, the library and
/// the recent books.
pub struct Ctx<'a> {
    pub reader: Option<&'a Reader>,
    /// `None` until the library is first opened.
    pub library: Option<Result<&'a [String], &'a StorageError>>,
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

/// A recently opened book, for home.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: String,
    pub title: String,
    /// 0.0 to 1.0.
    pub progress: f32,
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
        Screen::Library { page } => library(frame, ctx.library, page),
        Screen::Notice => notice(frame, ctx.notice_title, ctx.notice),
        Screen::Stub(stub) => self::stub(frame, stub),
    }
}

/// The books on the card as a paged list: title, and the folder under it.
/// Interim until M4's library with covers, sorting and folders.
fn library<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: Option<Result<&[String], &StorageError>>, page: u16) {
    strip(frame, false);
    frame.header(s::LIBRARY, true);
    let books = match books {
        Some(Ok(books)) if !books.is_empty() => books,
        Some(Err(StorageError::NoCard)) => return frame.empty(Icon::Sd, s::NO_CARD_TITLE, s::NO_CARD),
        Some(Err(_)) => return frame.empty(Icon::Alert, s::NO_CARD_TITLE, s::CARD_ERROR),
        _ => return frame.empty(Icon::Book, s::NO_BOOKS, s::NO_BOOKS_HINT),
    };
    let pages = books.len().div_ceil(LIBRARY_ROWS);
    let page = usize::from(page).min(pages - 1);
    let first = page * LIBRARY_ROWS;
    let shown = &books[first..(first + LIBRARY_ROWS).min(books.len())];
    frame.pager(page as u16, pages as u16);
    for (i, path) in shown.iter().enumerate() {
        let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir.trim_start_matches('/'));
        let folder = if folder.is_empty() { s::SD_CARD } else { folder };
        let row = Row::link(storage::stem(path), Action::OpenBook((first + i) as u16)).sub(folder);
        frame.row(&row, i + 1 < shown.len());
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
        Stub::Display => (s::DISPLAY, Icon::Sun, s::STUB_DISPLAY),
        Stub::TypographyOption => (s::TYPOGRAPHY, Icon::Type, s::STUB_TYPOGRAPHY_OPTION),
        Stub::Controls => (s::CONTROLS, Icon::Gear, s::STUB_CONTROLS),
        Stub::Power => (s::POWER, Icon::Battery, s::STUB_POWER),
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
