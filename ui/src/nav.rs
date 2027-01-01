//! Screens and navigation: a stack of screens, what each input does to it,
//! and which kind of refresh the change needs.
//!
//! Rules from the design spec: HOME goes home from anywhere, every screen
//! works by touch alone, lists are paged (PREV, NEXT, the volume keys and
//! swipes turn pages), and taps change only black and white pixels.

mod card;
mod clock;
mod library;
mod loading;
pub mod lookup;
pub mod net;
mod prerender;
#[cfg(feature = "remote")]
mod remote;
mod seen;
mod set_clock;
mod stats;
mod status_bar;
pub mod sync;
pub mod get_fonts;
pub mod transfer;
mod usb_drive;

use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use crate::{
    clock::{DateTime, Field},
    Key, SCREEN_SIZE, fonts,
    gfx::PAPER,
    input::{Event, KeySet, Swipe},
    reader::{
        Book, OpenError, Reader,
        engine::{self, FontEngine, Hinting, Render},
        layout::{self, Settings, Side},
        progress,
    },
    controls::{Command, Controls, Setting, Slot},
    device::Device,
    light::{self, Light},
    cover::{self, CoverError, Fit, Image},
    device::{Display, LockSource, Power},
    power::{self, Battery, Notice},
    ruled, statusbar,
    stats::{Event as StatsEvent, Pace, Timestamp, Tracker},
    library::{Library, Sort, View},
    screens::{self, Ctx, Details, LibraryPage, Lock, Page, Preview, Recent, RowState, Shelf},
    storage::{self, Storage, StorageError},
    strings as s,
    view::{Frame, Rows, Touched},
};
use loading::Job;
pub use card::Came;
pub use seen::Seen;
pub use usb_drive::Drive;
// The tests below check library statuses through `super::*`.
#[cfg(test)]
use crate::screens::Status;

/// Every screen Kinda can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    /// File browser and USB drive, opened from home's "..."
    /// (`03-files.html`).
    Files,
    /// The SD card as a disk on a PC (`20-usb-*.html`).
    UsbDrive(Drive),
    Settings,
    /// The firmware version and the device (`13-settings-about.html`).
    About,
    ReaderDefaults,
    /// Pick the dictionary (`13-settings-dictionary.html`).
    Dictionary { page: u8 },
    /// Status bar settings, a tab for each bar (`10-statusbar.html`).
    StatusBar { page: u8 },
    /// The items of one status bar slot (`10-statusbar-slot.html`).
    StatusSlot(statusbar::SlotId),
    /// One item of a slot: move it, remove it, or restyle a progress bar
    /// (`10-statusbar-item.html`). `index` is its place in the slot.
    StatusItem { slot: statusbar::SlotId, index: u8 },
    /// Pick the most a progress bar takes of its slot
    /// (`10-statusbar-width.html`).
    StatusWidth { slot: statusbar::SlotId, index: u8 },
    /// The items `slot` can still take (`10-statusbar-add.html`).
    StatusAdd { slot: statusbar::SlotId, page: u8 },
    /// The typography panel with its preview; three tabs: Style, Layout and
    /// Features (`09-typography*.html`). `chosen` is the number whose row
    /// has - and +. It's part of the screen, so a tap queued behind one that
    /// chooses another row is dropped like any tap aimed at an old screen.
    /// `Screen::typography` opens a tab.
    Typography { page: u8, chosen: Option<Stepped> },
    /// Pick the reader's font family, `FONT_ROWS` a page.
    Fonts { page: u16 },
    /// The Ruled Lines settings (`11-ruled-lines.html`).
    RuledLines,
    /// The open book.
    Reader,
    /// A word looked up: marked on the page, with a panel over it
    /// (`21-dictionary-*.html`), at this page of its entry. `number` tells
    /// one panel from the next.
    Lookup { number: u16, page: u16 },
    /// The reader menu over the page (`07-reader-menu.html`).
    ReaderMenu,
    /// Go to a chapter or a percent, over the menu (`07-reader-goto.html`).
    /// `value` is a contents entry (or a chapter, for a book without
    /// contents), or a percent.
    GoTo { mode: GoMode, value: u16 },
    /// The table of contents, `TOC_ROWS` entries per page (`08-toc.html`).
    Toc { page: u16 },
    /// Every book on the card, a page at a time, as a list with small covers
    /// or a cover grid (`04-library-*.html`).
    Library { page: u16 },
    /// The sort or folder picker over the library.
    LibraryPick(Pick),
    /// Details of library book `book` (`05-book-details.html`).
    Book { book: u16 },
    /// "Delete this book?" over its details.
    DeleteBook { book: u16 },
    /// A message, such as why a book didn't open.
    Notice,
    /// Power settings (`13-settings-power.html`).
    Power,
    /// Reading stats: a summary, then the books read, `STATS_ROWS` a page
    /// (`12-stats.html`, `12-stats-books.html`).
    Stats { page: u16 },
    /// Pick the daily reading goal.
    StatsGoal,
    /// Pick how long Kinda waits before sleeping.
    SleepAfter,
    /// Display settings (`13-settings-display.html`).
    Display,
    /// Pick how often a full refresh comes.
    RefreshEvery,
    /// Set the clock by hand (`13-settings-datetime.html`).
    DateTime,
    /// Controls settings (`13-settings-controls*.html`), in two tabs: the
    /// touch areas, then the keys.
    Controls { page: u8 },
    /// One key's press and hold (`13-settings-controls-key.html`).
    ControlKey(Key),
    /// Pick the value of one Controls row (`13-settings-key.html`).
    ControlPick(Setting),
    /// The lock screen, drawn before power-off (`01-lock-*.html`).
    Lock,
    /// Wi-Fi (`15-wifi*.html`, `16-keyboard-*.html`).
    Net(net::Page),
    /// A screen that a later milestone builds.
    Stub(Stub),
}

/// The typography values set with - and + in their row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stepped {
    /// The body size in px.
    Size,
    /// The line height, in % of the size.
    LineSpacing,
    /// Extra space after each letter, in px.
    LetterSpacing,
    /// One page margin in px.
    Margin(Side),
    /// Space between paragraphs, in 1/16 line.
    ParagraphSpacing,
    /// First-line indent, in tenths of an em.
    Indent,
    /// Text darkness in % (`engine::DARKNESS`), shown while anti-aliasing
    /// is on.
    Darkness,
    /// Text weight in 1/16 px.
    Weight,
}

/// What the go-to dialog picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoMode {
    /// A contents entry, or a chapter when the book has no contents. The
    /// dialog opens on this: it's what people use most.
    Chapter,
    Percent,
}

/// The library's pickers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Sort,
    Folder,
}

/// Screens still to come. Each says what it will do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stub {
    FileBrowser,
    /// A typography setting other than font and size.
    TypographyOption,
}

impl Screen {
    /// Tab `page` of Typography as it opens: Size is chosen already, since
    /// it's changed the most.
    pub const fn typography(page: u8) -> Self {
        Screen::Typography { page, chosen: if page == 0 { Some(Stepped::Size) } else { None } }
    }

    /// How many pages the screen has.
    pub const fn pages(self) -> u8 {
        match self {
            Screen::StatusBar { .. } => screens::STATUS_BAR_PAGES,
            Screen::Typography { .. } => screens::TYPOGRAPHY_PAGES,
            Screen::Controls { .. } => screens::CONTROLS_PAGES,
            Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => 1,
        }
    }

    const fn page(self) -> u8 {
        match self {
            Screen::StatusBar { page } | Screen::Typography { page, .. } | Screen::Controls { page } => page,
            Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => 0,
        }
    }

    const fn with_page(self, page: u8) -> Self {
        match self {
            Screen::StatusBar { .. } => Screen::StatusBar { page },
            Screen::Typography { .. } => Screen::typography(page),
            Screen::Controls { .. } => Screen::Controls { page },
            other @ (Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_)) => other,
        }
    }

}

/// What a tap on a screen element does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open(Screen),
    Back,
    PrevPage,
    NextPage,
    /// A settings screen: show this tab.
    Tab(u8),
    /// Open the library's book at this index.
    OpenBook(u16),
    /// Show the details of the library's book at this index.
    Details(u16),
    /// Library: list or cover grid.
    SetView(View),
    /// Library picker: the order, then back.
    SetSort(Sort),
    /// Library picker: one folder (an index into its folders), or all; then back.
    SetFolder(Option<u8>),
    /// Book details: mark the book finished.
    MarkFinished(u16),
    /// Book details: forget the book's progress.
    MarkUnread(u16),
    /// Delete confirm: delete the book and its progress.
    DeleteBook(u16),
    /// Open home's book at this index: 0 the current book, then the
    /// library row's.
    OpenRecent(u8),
    /// Reader page: open the menu. Menu: close it, back to the page.
    Menu(bool),
    /// Leave the book for the screen before it.
    CloseBook,
    /// Go to: switch between chapter and percent.
    GoMode(GoMode),
    /// Go to: change the value by this much.
    GoStep(i16),
    /// Go to: go there.
    GoConfirm,
    /// Contents: go to this entry.
    TocEntry(u16),
    /// Font list: use the family at this index.
    PickFont(u16),
    /// Typography: put - and + around this number.
    Choose(Stepped),
    /// Typography: change a number by this many of its units.
    Step(Stepped, i8),
    /// Typography: justify the text (true) or align it left.
    SetJustify(bool),
    /// Typography: draw EPUBs in their embedded fonts.
    SetBookFonts(bool),
    /// Typography: break words at line ends with a hyphen.
    SetHyphenation(bool),
    /// Typography: how glyphs are hinted.
    SetHinting(Hinting),
    /// Typography: smooth letter edges with grays (true), or draw text in
    /// black and white.
    SetAntiAlias(bool),
    /// Lookup: close the panel and take the word's mark off.
    CloseLookup,
    /// Lookup: look up the similar word at this place.
    SimilarWord(u8),
    /// Settings: use the dictionary at this place of the list, or none.
    PickDictionary(Option<u8>),
    /// The daily reading goal in minutes (0 none), then back.
    SetGoal(u16),
    /// Ruled Lines: use these settings.
    SetRuled(ruled::Settings),
    /// A tap that lands on something with no action (a bar, a dialog's
    /// background), so it doesn't reach what's under it.
    Nothing,
    /// Power settings: what the lock screen shows first.
    SetLock(LockSource),
    /// Power settings: how the book cover fills the lock screen.
    SetCoverFit(Fit),
    /// Sleep after this many minutes without input (0 never), then back.
    SetSleepAfter(u16),
    /// A full refresh every this many screen changes, then back.
    SetRefreshEvery(u8),
    /// Status bar settings: change the config. Adding or removing an item
    /// also goes back to its slot.
    EditBar(statusbar::Edit),
    /// Date and time: move one part of the time on screen by this much.
    StepClock(Field, i8),
    /// Date and time: set the clock to the time on screen, then back.
    SetClock,
    /// Controls picker: use these controls, then back.
    SetControls(Controls),
    /// A tap on a reader touch area: what it's set to do.
    Run(Command),
    /// Display settings: open the frontlight pull-down.
    PullDown,
    /// Close the overlay (the low battery dialog's OK, a tap below the
    /// pull-down).
    CloseOverlay,
    /// Pull-down: the frontlight on or off.
    LightToggle,
    /// Pull-down: brightness (or warmth) up or down by `delta` percent.
    LightStep { warmth: bool, delta: i8 },
    /// Pull-down: brightness (or warmth) to this percent, from a tap on the track.
    LightSet { warmth: bool, value: u8 },
    /// A tap on a network screen.
    Net(net::Do),
}

/// What shows over the screen, whatever the screen is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// The low battery dialog, at this percent. Modal: it takes every
    /// input until closed.
    LowBattery(u8),
    /// The charging toast, at this percent. It goes after `TOAST_MS` or
    /// with the next input.
    Charging(u8),
    /// The toast that the card is out, over the page being read. It goes
    /// with the next input, or when the card is back.
    CardOut,
    /// The frontlight pull-down (`18-frontlight.html`), from a swipe down
    /// at the top edge or holding HOME. A tap below it, a swipe up or a key
    /// other than volume closes it.
    Frontlight,
}

/// Where the lock screen's own pictures go.
pub const SLEEP_DIR: &str = "/.kinda/sleep";
/// The most lock pictures listed; a folder with more picks among these.
const MAX_SLEEP_PICTURES: usize = 256;
/// The panel's size for the lock screen's pictures.
const SCREEN_W: u16 = 684;
const SCREEN_H: u16 = 1216;
const _: () = assert!(SCREEN_W as u32 == SCREEN_SIZE.width && SCREEN_H as u32 == SCREEN_SIZE.height);

/// How long a toast shows.
pub const TOAST_MS: u64 = 3000;

/// How long after a step the next one comes while - or + is held. A step
/// takes about 0.4 s on the device: 334 ms of panel update (a tap's, measured
/// 2026-12-09) and the draw. The rest is time to see the value and let go.
/// Weight and darkness update the whole screen, which takes longer, and now
/// and then with the full GC16 (about 0.65 s): the next step then follows as
/// soon as the panel shows the last one (`Ui::repeat_at`).
const REPEAT_MS: u64 = 500;

/// A - or + that's held down, and when it steps again.
#[derive(Clone, Copy, Debug)]
struct Repeat {
    which: Stepped,
    delta: i8,
    /// On the `tick` clock.
    due_ms: u64,
}

/// How the panel should show a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// A change in part of the screen: taps, and overlays opening and
    /// closing (the reader menu, go to, the pull-down). On the device, the
    /// tap table (`kinda_panel::waveform::TAP`) on every pixel of the changed
    /// region, so it draws the grays of UI text and those an overlay
    /// uncovers too.
    Partial,
    /// The dictionary's panel closes over the page: the whole page is driven
    /// again (`kinda_panel::drive::Close`), or the text that was under the
    /// panel would be darker than the rest.
    LookupClosed,
    /// A different screen, which may bring grays: the fast table
    /// (`kinda_panel::waveform::EVEN_BLACK`) on every pixel, and every few
    /// screens the full GC16, which clears ghosts.
    Screen,
    /// A reader page turn, driven as `Screen` is. `max` merges it with a
    /// partial change into a turn, where a screen change takes over whatever
    /// it merges with.
    Turn,
    /// Leaving a book for another screen: always the full GC16. The page's
    /// text leaves a ghost on the mostly white screen after it, which
    /// `Screen` is too weak to erase.
    Clean,
}

impl Refresh {
    /// The refresh that covers both `self` and `other`. A turn covers a
    /// partial change (the menu closing as a key turns the page): it drives
    /// the whole screen too.
    const fn max(self, other: Refresh) -> Refresh {
        match (self, other) {
            (Refresh::Partial, Refresh::Partial) => Refresh::Partial,
            (Refresh::LookupClosed | Refresh::Partial, Refresh::LookupClosed) | (Refresh::LookupClosed, Refresh::Partial) => Refresh::LookupClosed,
            (Refresh::Turn | Refresh::Partial | Refresh::LookupClosed, Refresh::Turn) | (Refresh::Turn, Refresh::Partial | Refresh::LookupClosed) => Refresh::Turn,
            (Refresh::Clean, _) | (_, Refresh::Clean) => Refresh::Clean,
            (Refresh::Screen, _) | (_, Refresh::Screen) => Refresh::Screen,
        }
    }
}

fn clamp<T: Ord + Copy>(v: T, range: &core::ops::RangeInclusive<T>) -> T {
    v.clamp(*range.start(), *range.end())
}

/// The typography settings saved in `state`, the design's where unset. Each
/// value is clamped to its range and snapped to its steps, so a
/// hand-edited file still steps cleanly.
fn restored(state: &progress::State) -> Settings {
    let mut s = Settings::default();
    if let Some(size) = state.size {
        s.size = clamp(size, &engine::SIZES);
    }
    if let Some(lh) = state.line_height {
        s.line_height = clamp((lh + 5) / 10 * 10, &layout::LINE_HEIGHTS);
    }
    if let Some(px) = state.letter_spacing {
        s.letter_spacing = clamp(px, &layout::LETTER_SPACINGS);
    }
    if let Some(justify) = state.justify {
        s.justify = justify;
    }
    if let Some(book_fonts) = state.book_fonts {
        s.book_fonts = book_fonts;
    }
    if let Some(hyphenate) = state.hyphenation {
        s.hyphenate = hyphenate;
    }
    if let Some(margins) = state.margins {
        for (side, px) in Side::ALL.into_iter().zip(margins) {
            s.margins.set(side, px);
        }
    }
    if let Some(space) = state.paragraph_space {
        s.paragraph_space = clamp(space, &layout::PARAGRAPH_SPACES);
    }
    if let Some(indent) = state.indent {
        s.indent = layout::sixteenths(clamp(layout::tenths(indent), &layout::INDENT_TENTHS));
    }
    s
}

/// Writes `settings`, `render` and `ruled` into `state`, but only what differs from
/// the defaults: a value left at its default follows a later firmware's
/// default instead of being pinned.
fn save_settings(state: &mut progress::State, settings: &Settings, render: Render, ruled: ruled::Settings) {
    let d = Settings::default();
    let differs = |a, b| (a != b).then_some(a);
    state.size = differs(settings.size, d.size);
    state.line_height = differs(settings.line_height, d.line_height);
    state.letter_spacing = (settings.letter_spacing != d.letter_spacing).then_some(settings.letter_spacing);
    state.justify = (settings.justify != d.justify).then_some(settings.justify);
    state.book_fonts = (settings.book_fonts != d.book_fonts).then_some(settings.book_fonts);
    state.hyphenation = (settings.hyphenate != d.hyphenate).then_some(settings.hyphenate);
    state.margins = (settings.margins != d.margins).then(|| Side::ALL.map(|side| settings.margins.get(side)));
    state.paragraph_space = (settings.paragraph_space != d.paragraph_space).then_some(settings.paragraph_space);
    state.indent = (settings.indent != d.indent).then_some(settings.indent);
    state.render = (render != Render::default()).then_some(render);
    state.ruled = (ruled != ruled::Settings::default()).then_some(ruled);
}

/// Writes the typography to `storage` if `unsaved`, and a font picked, and
/// clears both once that worked.
fn save_typography_to(storage: &mut impl Storage, unsaved: &mut bool, font: &mut Option<(String, [Option<String>; 4])>, settings: &Settings, (render, ruled): (Render, ruled::Settings)) -> Result<(), StorageError> {
    if !*unsaved && font.is_none() {
        return Ok(());
    }
    progress::update_state(storage, |state| {
        if *unsaved {
            save_settings(state, settings, render, ruled);
        }
        if let Some((name, files)) = &*font {
            state.font = Some(name.clone());
            state.font_files = files.clone();
        }
    })?;
    (*unsaved, *font) = (false, None);
    Ok(())
}

/// A family's files on the card in `Face` order, for the state.
fn card_files(family: &fonts::Family) -> [Option<String>; 4] {
    family.faces.clone().map(|f| match f {
        Some(fonts::Source::Card(path)) => Some(path),
        _ => None,
    })
}

/// Deepest the screen stack goes. Opening more drops the oldest above home.
/// The deepest path has 9: a book from its details, then a status bar item's
/// width from the reader menu. The lock screen goes over any of them.
const MAX_DEPTH: usize = 10;

/// Contents rows per page (96 px rows between the header and the pager).
pub const TOC_ROWS: usize = 10;
/// Font families per page of the font list (120 px rows).
pub const FONT_ROWS: usize = 8;

/// What a frame drew over the reader's page.
#[derive(Clone, Copy, Debug)]
struct Covered {
    /// The screen's own: the menu's bars, go to's dialog.
    chrome: Rows,
    overlay: Rows,
    /// A looked-up word's mark. It's part of `chrome` too, but another mark
    /// in the same rows has other pixels.
    marks: Rows,
}

/// The whole UI: the screen stack, what still needs drawing, and the open
/// book.
pub struct Ui<S: Storage> {
    /// Never empty; the bottom is always home.
    stack: Vec<Screen>,
    dirty: Option<Refresh>,
    storage: S,
    settings: Settings,
    /// The reader's fonts, loaded when the first book opens and kept
    /// (with their glyph cache) across books.
    engine: Option<Rc<FontEngine>>,
    /// The font families, listed when the font list opens.
    families: Vec<fonts::Family>,
    /// The font or size changed: the open book is laid out again when its
    /// page next shows, not on every step of the size.
    restyle: bool,
    /// How text turns into ink (anti-aliasing, darkness, weight, hinting).
    render: Render,
    /// Whether the last frame drew with anti-aliasing on, and so showed the
    /// Text darkness row. A tap is hit-tested against the settings as they
    /// are now, so without this a tap queued behind one on the toggle would
    /// land on a row the panel hasn't shown yet. Any other row that a
    /// toggle makes appear on its own screen needs the same.
    darkness_row_drawn: bool,
    /// The size, `render` or `ruled` changed since they were saved. `persist`
    /// saves them, but not while Typography is up.
    typography_unsaved: bool,
    /// How the typography panel draws its sample: in black and white from a
    /// step that moves text until the next whole-screen update.
    preview: Preview,
    /// The step a held - or + repeats, until the finger lifts.
    repeating: Option<Repeat>,
    reader: Option<Reader>,
    /// The books on the card, read when the library first opens.
    library: Option<Result<Library, StorageError>>,
    /// The library page on screen, with its covers and statuses.
    library_page: LibraryPage,
    /// When the indexing popup last showed its progress, on the `tick` clock.
    index_drawn_ms: u64,
    /// What book details show.
    details: Option<Details>,
    /// What home shows of the books: the current one and the library row.
    shelf: Shelf,
    /// The firmware's version for About, from `set_version`.
    version: Option<&'static str>,
    /// What `Screen::Notice` says, under this title.
    notice: String,
    notice_title: &'static str,
    /// Ruled Lines settings; off until changed.
    ruled: ruled::Settings,
    /// The status bar config, `/.kinda/statusbar.conf`, parsed once here so
    /// a redraw only renders it.
    status_bar: statusbar::Config,
    /// Which parts of `status_bar` changed since it was saved.
    status_bar_unsaved: statusbar::Changes,
    /// `status_bar` came from the card (or the card has none), as
    /// `device_loaded` says for `device`.
    status_bar_loaded: bool,
    /// The file on the card says more than `status_bar` holds (a line that
    /// didn't parse): it's copied aside before a save replaces it.
    status_bar_bad_file: bool,
    /// Reading Stats, once the card gave its history.
    stats: Option<Tracker>,
    /// The time from the RTC at the last `set_time`, `None` while unset.
    /// `now()` moves it on by the `tick` clock.
    now: Option<Timestamp>,
    /// The `tick` clock at the last `set_time`.
    now_set_ms: u64,
    /// The time stepped on the "Date and time" screen.
    clock_draft: DateTime,
    /// A time the user set, on its way to the RTC.
    clock_request: set_clock::Request,
    /// `bar_clock()` as the last render drew it.
    clock_drawn: Option<u64>,
    /// Why the last try to load `stats` failed. It isn't tried again on
    /// every input, only where `retry_stats` is called.
    stats_error: Option<StorageError>,
    /// Page turns `stats` hasn't been told of: (when, forward). See
    /// `nav/stats.rs`.
    turns: Vec<(Option<Timestamp>, bool)>,
    /// How fast the open book is read, for the status bar's time left: as
    /// of its session's start, so it holds still from page to page.
    pace: Option<Pace>,
    /// The books on the stats page shown.
    stats_books: Vec<screens::StatsBook>,
    /// A stats session is open: `Opened` was sent without `Closed`.
    session: bool,
    /// The battery and whether its warning showed.
    power: power::Monitor,
    overlay: Option<Overlay>,
    /// Frontlight, power and display settings, `/.kinda/device.json`.
    device: Device,
    /// Which settings of `device` changed since it was saved.
    device_unsaved: DeviceChanges,
    /// `device` came from the card (or the card has none), so saving it
    /// can't overwrite settings a failed read missed.
    device_loaded: bool,
    /// What's dirty is only inside the overlay (see `mark_overlay`).
    overlay_only: bool,
    /// What's dirty is only what goes over the reader's page: the page in
    /// the last frame stays (see `mark_chrome`).
    page_kept: bool,
    /// The rows the last render's chrome and overlay covered, if it drew
    /// the reader's page.
    drawn: Option<Covered>,
    /// When the overlay goes by itself, on the `tick` clock.
    overlay_until: Option<u64>,
    /// What the last draw had up.
    overlay_drawn: Option<Overlay>,
    /// Milliseconds since start, from the last `tick`.
    clock_ms: u64,
    /// When the last input came, on the `tick` clock: auto-sleep counts from it.
    input_ms: u64,
    /// POWER was pressed, or nothing happened for the sleep time: the
    /// firmware draws the lock screen and powers off.
    sleep_wanted: bool,
    /// What the lock screen shows, worked out in `lock`.
    lock: Option<Lock>,
    /// Slow work waiting behind the "Loading" popup (`nav/loading.rs`).
    waiting: Option<loading::Waiting>,
    /// The card is with a PC, or was: no file is touched any more (see
    /// `lend_card`).
    card_lent: bool,
    /// The card was taken out and isn't back (`nav/card.rs`).
    card_out: bool,
    /// Fonts were loaded, or a book laid out, while the card was out: some
    /// may be missing.
    fonts_doubtful: bool,
    /// A font family picked but not saved yet, and its files.
    font_unsaved: Option<(String, [Option<String>; 4])>,
    /// What the reading history on the card was when `stats` last read or
    /// wrote it (`stats::history_mark`).
    history_seen: Option<u64>,
    /// The user left the USB drive while the card was lent.
    drive_left: bool,
    /// The dictionaries, and the one in use (`nav/lookup.rs`).
    dictionary: lookup::Dictionaries,
    /// The looked-up word and its panel. `Some` while `Screen::Lookup` is on
    /// the stack.
    lookup: Option<lookup::Lookup>,
    /// How many panels showed, for `Screen::Lookup::number`. Wraps.
    lookups: u16,
    /// A word was looked up since the last page turn.
    looked_up: bool,
    /// Give the first turn after a lookup a full refresh.
    clean_lookups: bool,
    /// Bumped by every `mark`: anything but a page turn, the menu, go to,
    /// an overlay or a battery reading may change how the reader page
    /// looks, so a page drawn ahead under an older count is stale (see
    /// `prerender`). Wraps: only equality counts.
    style: u32,
    /// What `prerender` last drew on its target, if that's still there.
    prerendered: Option<prerender::PageKey>,
    /// Wi-Fi and what runs over it (`nav/net.rs`).
    net: net::Net,
}

/// Which device settings changed since the last save, so a late first read
/// of `device.json` keeps those and takes the rest from the card. The light,
/// power and display are tracked field by field: one tap sets one field, and the
/// others still hold defaults that must not replace what the card has.
/// The controls are tracked the same way, per slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeviceChanges {
    light_on: bool,
    brightness: bool,
    warmth: bool,
    sleep_after_min: bool,
    lock: bool,
    cover: bool,
    refresh_every: bool,
    layout: bool,
    /// Bit `i` for `Slot::ALL[i]`.
    slots: u32,
}

const _: () = assert!(Slot::ALL.len() <= u32::BITS as usize, "one bit of `DeviceChanges::slots` per slot");

impl DeviceChanges {
    const NONE: Self = Self {
        light_on: false,
        brightness: false,
        warmth: false,
        sleep_after_min: false,
        lock: false,
        cover: false,
        refresh_every: false,
        layout: false,
        slots: 0,
    };

    /// Marks the light's fields that differ between `old` and `new`.
    fn note_light(&mut self, old: Light, new: Light) {
        // Every field by name, so a new one fails the build here.
        let Light { on, brightness, warmth } = new;
        self.light_on |= on != old.on;
        self.brightness |= brightness != old.brightness;
        self.warmth |= warmth != old.warmth;
    }

    /// Marks the power fields that differ between `old` and `new`.
    fn note_power(&mut self, old: Power, new: Power) {
        let Power { sleep_after_min, lock, cover } = new;
        self.sleep_after_min |= sleep_after_min != old.sleep_after_min;
        self.lock |= lock != old.lock;
        self.cover |= cover != old.cover;
    }

    /// Marks the display fields that differ between `old` and `new`.
    fn note_display(&mut self, old: Display, new: Display) {
        let Display { refresh_every } = new;
        self.refresh_every |= refresh_every != old.refresh_every;
    }

    /// Marks the layout and the slots that differ between `old` and `new`.
    fn note_controls(&mut self, old: Controls, new: Controls) {
        self.layout |= new.layout != old.layout;
        for (i, &slot) in Slot::ALL.iter().enumerate() {
            if new.get(slot) != old.get(slot) {
                self.slots |= 1 << i;
            }
        }
    }

    /// The settings to save after a late read: `card`'s, with each one
    /// changed since taken from `ours`.
    fn merged(self, ours: &Device, mut card: Device) -> Device {
        /// `ours` over `card` if it changed.
        fn keep<T: Copy>(changed: bool, ours: T, card: &mut T) {
            if changed {
                *card = ours;
            }
        }
        // Every flag by name, so a new one fails the build until it is applied.
        let Self { light_on, brightness, warmth, sleep_after_min, lock, cover, refresh_every, layout, slots } = self;
        keep(light_on, ours.light.on, &mut card.light.on);
        keep(brightness, ours.light.brightness, &mut card.light.brightness);
        keep(warmth, ours.light.warmth, &mut card.light.warmth);
        keep(sleep_after_min, ours.power.sleep_after_min, &mut card.power.sleep_after_min);
        keep(lock, ours.power.lock, &mut card.power.lock);
        keep(cover, ours.power.cover, &mut card.power.cover);
        keep(refresh_every, ours.display.refresh_every, &mut card.display.refresh_every);
        keep(layout, ours.controls.layout, &mut card.controls.layout);
        for (i, &slot) in Slot::ALL.iter().enumerate() {
            if slots & (1 << i) != 0 {
                card.controls = card.controls.with(slot, ours.controls.get(slot));
            }
        }
        card
    }
}


/// `path`'s cover at `size` for home: the one `old` holds if it's the same
/// book at the same size, so a return home reads nothing; else from the
/// card's cache, decoding it the first time. `None` if the book has none
/// (home draws a placeholder card).
fn home_cover(storage: &mut impl Storage, old: &Shelf, path: &str, (w, h): (u16, u16)) -> Option<Rc<Image>> {
    shown_cover(old, path, (w, h)).or_else(|| cover::load(storage, path, w, h, Fit::Crop).ok().map(Rc::new))
}

/// `path`'s cover for home's library row, from what home showed or the
/// card's cache only: never decodes. The flag says it isn't cached yet (as
/// opposed to the book having none), so the library makes it.
fn row_cover(storage: &mut impl Storage, old: &Shelf, path: &str) -> (Option<Rc<Image>>, bool) {
    let (w, h) = screens::COVER_M;
    if let Some(image) = shown_cover(old, path, (w, h)) {
        return (Some(image), false);
    }
    match cover::cached(storage, path, w, h, Fit::Crop) {
        Ok(Some(image)) => (Some(Rc::new(image)), false),
        Ok(None) => (None, true),
        // No cover, or a card error: the placeholder card, nothing to make.
        Err(CoverError::NoCover | CoverError::Bad | CoverError::Storage(_)) => (None, false),
    }
}

/// The cover home already shows for `path` at this size, if any.
fn shown_cover(old: &Shelf, path: &str, (w, h): (u16, u16)) -> Option<Rc<Image>> {
    let size = Size::new(u32::from(w), u32::from(h));
    old.current.iter().chain(&old.row).find(|r| r.path == path).and_then(|r| r.cover.clone()).filter(|c| c.size() == size)
}

impl<S: Storage> Ui<S> {
    /// Starts on home, with the whole screen to draw.
    pub fn new(storage: S) -> Self {
        *Self::boxed(storage)
    }

    /// `new`, on the heap while it reads the card: making a cover there takes
    /// over 36 KB of the firmware's stack, and a `Ui` is over 3 KB more.
    fn boxed(storage: S) -> Box<Self> {
        let mut ui = Self::unread(storage);
        ui.read_card();
        ui
    }

    /// With nothing read from the card. Not inlined, so its copy on the stack
    /// is gone before the card is read.
    #[inline(never)]
    fn unread(storage: S) -> Box<Self> {
        let mut stack = Vec::with_capacity(MAX_DEPTH);
        stack.push(Screen::Home);
        Box::new(Self {
            stack,
            dirty: Some(Refresh::Screen),
            style: 0,
            prerendered: None,
            storage,
            settings: Settings::default(),
            engine: None,
            families: Vec::new(),
            restyle: false,
            render: Render::default(),
            darkness_row_drawn: Render::default().antialias,
            typography_unsaved: false,
            preview: Preview::default(),
            repeating: None,
            reader: None,
            library: None,
            library_page: LibraryPage::default(),
            index_drawn_ms: 0,
            details: None,
            shelf: Shelf::default(),
            version: None,
            notice: String::new(),
            notice_title: s::CANT_OPEN,
            ruled: ruled::Settings::default(),
            status_bar: statusbar::Config::default(),
            status_bar_unsaved: statusbar::Changes::default(),
            status_bar_loaded: false,
            status_bar_bad_file: false,
            stats: None,
            stats_error: None,
            turns: Vec::new(),
            pace: None,
            stats_books: Vec::new(),
            now: None,
            now_set_ms: 0,
            clock_draft: DateTime::START,
            clock_request: set_clock::Request::None,
            clock_drawn: None,
            session: false,
            power: power::Monitor::default(),
            overlay: None,
            device: Device::default(),
            device_unsaved: DeviceChanges::NONE,
            device_loaded: false,
            overlay_only: false,
            page_kept: false,
            drawn: None,
            overlay_until: None,
            overlay_drawn: None,
            clock_ms: 0,
            input_ms: 0,
            sleep_wanted: false,
            lock: None,
            waiting: None,
            card_lent: false,
            card_out: false,
            fonts_doubtful: false,
            font_unsaved: None,
            history_seen: None,
            drive_left: false,
            dictionary: lookup::Dictionaries::default(),
            lookup: None,
            lookups: 0,
            looked_up: false,
            clean_lookups: false,
            net: net::Net::default(),
        })
    }

    fn read_card(&mut self) {
        let state = progress::load_state(&mut self.storage);
        self.settings = restored(&state);
        if let Some(render) = state.render {
            self.render = render.clamped();
            self.darkness_row_drawn = self.render.antialias;
        }
        if let Some(ruled) = state.ruled {
            self.ruled = ruled.clamped();
        }
        self.dictionary = lookup::Dictionaries::from_state(&state);
        self.load_stats();
        self.recent_from(&state);
        if let Ok(device) = Device::load(&mut self.storage) {
            self.device = device;
            self.device_loaded = true;
        }
        self.load_status_bar();
    }

    /// Home's books, from the saved state: the current book with its
    /// progress, and the library row. Called on arriving home, not on each
    /// draw: it reads the card. Lists the card's books the first time.
    fn load_recent(&mut self) {
        let state = progress::load_state(&mut self.storage);
        self.recent_from(&state);
    }

    fn recent_from(&mut self, state: &progress::State) {
        let old = core::mem::take(&mut self.shelf);
        // Listed once: the card's books don't change while Kinda runs. A
        // failed listing (no card) tries again on the next return home.
        if !matches!(self.library, Some(Ok(_))) {
            self.library = Some(Library::scan(&mut self.storage, state.recent.clone()));
        }
        let library = self.library.as_ref().and_then(|l| l.as_ref().ok());
        let title_of = |path: &str| match &self.reader {
            Some(r) if r.book().path == path => r.book().title.clone(),
            _ => library.and_then(|l| l.find(path).and_then(|i| l.book(i))).map_or_else(|| String::from(storage::stem(path)), |b| b.title.clone()),
        };
        let current_path = state.recent.first().cloned();
        let current = current_path.map(|path| {
            let progress = progress::load(&mut self.storage, &path).map_or(0.0, |s| s.progress);
            let title = title_of(&path);
            let cover = home_cover(&mut self.storage, &old, &path, screens::COVER_L);
            Recent { path, title, progress, cover }
        });
        let row = library.map(|l| l.home_row(&state.recent, current.as_ref().map(|c| c.path.as_str()))).unwrap_or_default();
        let books: Vec<(usize, String, String)> =
            row.books.iter().filter_map(|&i| library.and_then(|l| l.book(i)).map(|b| (i, b.path.clone(), b.title.clone()))).collect();
        let row_state = match &self.library {
            Some(Err(StorageError::NoCard)) => RowState::NoCard,
            Some(Err(StorageError::Io | StorageError::NotFound | StorageError::TooBig)) => RowState::CardError,
            Some(Ok(l)) if l.is_empty() => RowState::NoBooks,
            Some(Ok(_)) if books.is_empty() => RowState::OnlyCurrent,
            Some(Ok(_)) | None => RowState::Books,
        };
        let mut missing: Vec<usize> = Vec::new();
        let row_books = books
            .into_iter()
            .map(|(i, path, title)| {
                let (cover, miss) = row_cover(&mut self.storage, &old, &path);
                if miss {
                    missing.push(i);
                }
                Recent { path, title, progress: 0.0, cover }
            })
            .collect();
        // Made the next time the library indexes, never here: a decode can
        // take most of a second, and home shows placeholder cards till then.
        if let Some(Ok(library)) = &mut self.library {
            for i in missing {
                library.requeue(i);
            }
        }
        self.shelf = Shelf { current, row: row_books, more: row.more, state: row_state };
    }

    /// Home's book `i`: 0 the current book, then the library row's.
    fn shelf_book(&self, i: u8) -> Option<&Recent> {
        match usize::from(i).checked_sub(1) {
            None => self.shelf.current.as_ref(),
            Some(i) => self.shelf.row.get(i),
        }
    }

    /// The firmware's version, for About. The firmware passes its crate's
    /// version, the sim its own.
    pub fn set_version(&mut self, version: &'static str) {
        self.version = Some(version);
    }

    /// Saves what changed: the reading position, every few page turns while
    /// reading and at once elsewhere. Call it after the panel shows an
    /// update, so a page turn isn't slowed by the card.
    pub fn persist(&mut self) {
        if self.card_lent {
            return;
        }
        let reading = self.screen() == Screen::Reader;
        self.record_turns();
        self.save(!reading);
        // Each step would cost a card write: save once Typography is left.
        if !matches!(self.screen(), Screen::Typography { .. }) {
            self.save_typography();
        }
        // Moving an item steps too. An unread file waits for `edit_bar` or
        // `flush`: reading it could change what the panel just showed.
        if self.status_bar_loaded && !matches!(self.screen(), Screen::StatusItem { .. }) {
            self.save_status_bar();
        }
    }

    /// Saves everything now, before power-off.
    pub fn flush(&mut self) {
        if self.card_lent {
            return;
        }
        self.save(true);
        self.save_typography();
        self.save_device();
        self.save_status_bar();
        self.save_dictionary();
        self.save_net();
    }

    /// Saves the typography and a picked font if they changed. A failed read
    /// or write tries again at the next save.
    fn save_typography(&mut self) {
        let Self { storage, typography_unsaved, font_unsaved, settings, render, ruled, .. } = self;
        #[expect(clippy::let_underscore_must_use, reason = "It stays unsaved for the next try.")]
        let _ = save_typography_to(storage, typography_unsaved, font_unsaved, settings, (*render, *ruled));
    }

    /// A - or +: changes `which` by `delta` of its units, within its range,
    /// and returns whether that changed it. Darkness and weight change how
    /// text inks; the others lay the book out again when its page next shows.
    fn step(&mut self, which: Stepped, delta: i8) -> bool {
        let d = i32::from(delta);
        let mut s = self.settings;
        match which {
            // `set_render` clamps: plus at 100% and minus at 0% change nothing.
            Stepped::Darkness => return self.set_render(Render { darkness: self.render.darkness.saturating_add_signed(delta), ..self.render }),
            Stepped::Weight => return self.set_render(Render { weight16: self.render.weight16.saturating_add(delta), ..self.render }),
            Stepped::Size => s.size = clamp(s.size.saturating_add_signed(d), &engine::SIZES),
            Stepped::LineSpacing => s.line_height = clamp(s.line_height.saturating_add_signed(d), &layout::LINE_HEIGHTS),
            Stepped::LetterSpacing => s.letter_spacing = clamp(s.letter_spacing.saturating_add_signed(delta), &layout::LETTER_SPACINGS),
            Stepped::Margin(side) => s.margins.set(side, s.margins.get(side).saturating_add_signed(d)),
            Stepped::ParagraphSpacing => s.paragraph_space = clamp(s.paragraph_space.saturating_add_signed(i16::from(delta)), &layout::PARAGRAPH_SPACES),
            Stepped::Indent => s.indent = layout::sixteenths(clamp(layout::tenths(s.indent) + i16::from(delta), &layout::INDENT_TENTHS)),
        }
        if s == self.settings {
            return false;
        }
        self.settings = s;
        self.typography_unsaved = true;
        self.restyle = true;
        self.preview = Preview::Fast;
        // A step redraws only the row's value and the preview: the tap
        // update (design rule 1).
        self.mark(Refresh::Partial);
        true
    }

    /// Puts - and + around `which`'s value on the typography panel.
    fn choose(&mut self, which: Stepped) {
        let Screen::Typography { page, chosen } = self.screen() else { return };
        // Darkness only shows in gray edges: no row while anti-aliasing is off.
        if chosen == Some(which) || which == Stepped::Darkness && !self.render.antialias {
            return;
        }
        *self.stack.last_mut().expect("never empty") = Screen::Typography { page, chosen: Some(which) };
        // Weight and darkness show in the sample's grays: bring those back
        // before the first step, if steps of another number took them away.
        let needs_grays = matches!(which, Stepped::Darkness | Stepped::Weight) && self.preview == Preview::Fast;
        self.mark(if needs_grays { Refresh::Screen } else { Refresh::Partial });
    }

    /// When a held - or + steps again. Not while a change waits to be drawn:
    /// the panel shows every step before the next one, so none queue up and
    /// lifting the finger stops at the value shown, or one after it.
    fn repeat_at(&self) -> Option<u64> {
        self.repeating.filter(|_| self.dirty.is_none()).map(|r| r.due_ms)
    }

    /// Steps again if it's time to; returns whether it was.
    fn repeat_step(&mut self) -> bool {
        if self.repeat_at().is_none_or(|due_ms| due_ms > self.clock_ms) {
            return false;
        }
        if let Some(Repeat { which, delta, .. }) = self.repeating.take() {
            self.step_held(which, delta);
        }
        true
    }

    /// Stops a held - or +, as lifting the finger does, but it's no input.
    /// For a step the panel didn't show: the next ones would go on unseen.
    pub fn stop_repeat(&mut self) {
        self.repeating = None;
    }

    /// A step of a - or + that's held: more follow unless it changed
    /// nothing, at the end of the range.
    fn step_held(&mut self, which: Stepped, delta: i8) {
        if self.step(which, delta) {
            self.repeating = Some(Repeat { which, delta, due_ms: self.clock_ms.saturating_add(REPEAT_MS) });
        }
    }

    /// Uses `render` for the reader's text, from now on and after restarts.
    /// Returns whether it changed.
    fn set_render(&mut self, render: Render) -> bool {
        let render = render.clamped();
        let changed = render != self.render;
        if changed {
            self.render = render;
            self.typography_unsaved = true;
            if let Some(engine) = &self.engine {
                engine.set_render(render);
            }
            // A whole-screen update, not the tap update a size step gets:
            // every glyph of the preview changes how it's drawn, and a
            // screen update counts towards the next full GC16, which clears
            // what the other mode left (taps don't count).
            self.mark(Refresh::Screen);
        }
        changed
    }

    /// Text darkness's row goes with anti-aliasing, and its - and + too.
    fn set_antialias(&mut self, antialias: bool) {
        if let Some(Screen::Typography { chosen, .. }) = self.stack.last_mut()
            && !antialias
            && *chosen == Some(Stepped::Darkness)
        {
            *chosen = None;
        }
        self.set_render(Render { antialias, ..self.render });
    }

    /// Uses `ruled` for the reader's page, from now on and after restarts.
    /// The text stays where it is, so the book isn't laid out again.
    fn set_ruled(&mut self, ruled: ruled::Settings) {
        let ruled = ruled.clamped();
        if ruled != self.ruled {
            self.ruled = ruled;
            self.typography_unsaved = true;
            // The sample's text and rules may be gray: a gray update.
            self.mark(Refresh::Screen);
        }
    }

    /// The device is about to sleep (power off): tells Reading Stats, saves
    /// everything and closes the card. Call it last: the card stays closed.
    pub fn sleep(&mut self) {
        // Saved and closed already.
        if self.card_lent {
            return;
        }
        self.load_stats();
        self.record_turns();
        self.note_pages_left();
        let at = self.now();
        if let Some(stats) = &mut self.stats {
            stats.record(StatsEvent::Sleeping { at }, &mut stats::Noted { storage: &mut self.storage, seen: &mut self.history_seen });
        }
        if self.session {
            self.note_finished();
        }
        self.session = false;
        self.flush();
        self.storage.close();
    }

    /// The time since start, in ms. Call it before `handle`, `set_battery`
    /// and `set_time`, and again at `deadline`: a toast goes then, and the
    /// status bar's clock turns.
    pub fn tick(&mut self, ms: u64) {
        self.clock_ms = ms;
        if self.overlay_until.is_some_and(|until| ms >= until) {
            self.close_overlay();
        }
        if self.sleep_at().is_some_and(|at| ms >= at) {
            self.sleep_wanted = true;
        }
        self.mark_if_bar_clock_changed();
        self.tick_transfer();
    }

    /// Whether a modal popup (loading or indexing) is up. Part of what the
    /// user saw: a tap queued while it was up mustn't land on what's under
    /// it once it goes.
    pub fn modal(&self) -> bool {
        self.waiting.is_some() || self.library_page.popup && matches!(self.screen(), Screen::Library { .. } | Screen::LibraryPick(_))
    }

    /// Runs the job behind the "Loading" popup, once that's drawn, or the
    /// next step of a held - or +, or one step of background work (the
    /// library indexing new books or making covers); returns whether there
    /// was any. Call it only when woken by the deadline, then draw before
    /// taking more input: a step can reorder the list, and a tap must hit
    /// what the user saw.
    pub fn work(&mut self) -> bool {
        if self.job_due() {
            self.run_job();
            return true;
        }
        if self.repeat_step() || self.dictionary_step() {
            return true;
        }
        let busy = self.library_work();
        if busy {
            self.library_step();
        }
        busy
    }

    /// When `tick` (and `work`) must run next for something to change by
    /// itself. While a job waits behind its popup, or the library has work
    /// (new books to read, covers to make: a step at a time, between
    /// inputs), that's now.
    pub fn deadline(&self) -> Option<u64> {
        let work = (self.job_due() || self.library_work() || self.dictionary_work()).then_some(self.clock_ms);
        [self.overlay_until, self.sleep_at(), work, self.repeat_at(), self.bar_clock_deadline(), self.net.transfer().show_at()].into_iter().flatten().min()
    }

    /// When Kinda sleeps if nothing happens, unless it never does.
    fn sleep_at(&self) -> Option<u64> {
        // Not while a PC has the card: sleep would cut a copy short. Nor
        // while the radio works: its jobs end by themselves.
        if self.screen() == Screen::UsbDrive(Drive::Connected) || self.net_busy() {
            return None;
        }
        let minutes = self.device.power.sleep_after_min;
        (minutes > 0 && !self.sleep_wanted).then(|| self.input_ms.saturating_add(u64::from(minutes) * 60_000))
    }

    /// Whether Kinda should sleep now: POWER was pressed, or the sleep time
    /// passed. The firmware then calls `lock`, shows it, and calls `sleep`.
    pub fn wants_sleep(&self) -> bool {
        self.sleep_wanted
    }

    /// Puts the lock screen up for the power-off: the last book's cover
    /// unless it's finished, else a picture from `/.kinda/sleep/`, else the
    /// built-in art, as the Power settings choose. Reads the card, so call it
    /// before `sleep`.
    pub fn lock(&mut self) {
        // Asked once: if power stays on, `wants_sleep` doesn't ask again.
        self.sleep_wanted = false;
        // The user chose to sleep over what was loading.
        self.waiting = None;
        self.repeating = None;
        let lock = self.lock_view();
        self.lock = Some(lock);
        self.close_overlay();
        if self.screen() != Screen::Lock {
            self.push(Screen::Lock);
        }
        self.mark(Refresh::Screen);
    }

    fn lock_view(&mut self) -> Lock {
        if self.card_lent {
            return Lock::Art;
        }
        let power = self.device.power;
        let (w, h) = (SCREEN_W, SCREEN_H);
        if power.lock == LockSource::Book {
            let book = self.reader.as_ref().map(|r| r.book().path.clone()).or_else(|| self.shelf.current.as_ref().map(|r| r.path.clone()));
            if let Some(book) = book {
                let saved = progress::load(&mut self.storage, &book);
                let progress = saved.as_ref().map_or(0.0, |s| s.progress);
                let finished = saved.as_ref().is_some_and(|s| s.finished);
                if !finished && let Ok(cover) = cover::load(&mut self.storage, &book, w, h, power.cover) {
                    let reader = self.reader.as_ref().filter(|r| r.book().path == book);
                    let chapter = reader.and_then(Reader::chapter_title).map_or_else(String::new, String::from);
                    let page = reader.map(|r| {
                        let (at, of) = r.page_in_chapter();
                        (u32::try_from(at).unwrap_or(u32::MAX).saturating_add(1), u32::try_from(of).unwrap_or(u32::MAX))
                    });
                    // Fits: progress is 0.0 to 1.0.
                    let percent = (progress.clamp(0.0, 1.0) * 100.0) as u8;
                    return Lock::Book { cover: Rc::new(cover), percent, chapter, page };
                }
            }
        }
        if power.lock != LockSource::Art {
            let pictures = self.storage.files(SLEEP_DIR, cover::is_image, MAX_SLEEP_PICTURES).unwrap_or_default();
            // The clock since start is as good as random for a pick at sleep.
            let pick = usize::try_from(self.clock_ms).unwrap_or(0).checked_rem(pictures.len());
            if let Some(path) = pick.and_then(|i| pictures.get(i))
                && let Ok(image) = cover::load(&mut self.storage, path, w, h, Fit::Fit)
            {
                return Lock::Picture(Rc::new(image));
            }
        }
        Lock::Art
    }

    /// A new battery reading; `None` if the gauge didn't answer. Redraws
    /// what shows it, and warns or says it's charging.
    pub fn set_battery(&mut self, battery: Option<Battery>) {
        let (changed, notice) = self.power.update(battery);
        if changed {
            // The firmware skips the update if no pixel changed (a screen
            // without the battery on it).
            self.mark_same_style(Refresh::Partial);
        }
        match notice {
            Some(Notice::Low(percent)) => self.show(Overlay::LowBattery(percent), None),
            Some(Notice::Charging(percent)) => self.show(Overlay::Charging(percent), Some(self.clock_ms + TOAST_MS)),
            None => {}
        }
    }

    pub fn battery(&self) -> Option<Battery> {
        self.power.battery()
    }

    /// What shows over the screen, if anything.
    pub fn overlay(&self) -> Option<Overlay> {
        self.overlay
    }

    fn show(&mut self, overlay: Overlay, until: Option<u64>) {
        // A held - or + doesn't step on under a dialog or a toast.
        self.repeating = None;
        // A toast doesn't take the pull-down from under a finger. The
        // charging toast does replace the low battery dialog: plugged in,
        // it's no longer true.
        if matches!(overlay, Overlay::Charging(_)) && self.overlay == Some(Overlay::Frontlight) {
            return;
        }
        if self.overlay == Some(Overlay::Frontlight) {
            self.save_device();
        }
        if self.overlay != Some(overlay) {
            // Only the overlay's area changes: the firmware drives that
            // region, grays and all.
            if self.overlay.replace(overlay).is_none() {
                self.mark_overlay();
            } else {
                self.mark_chrome();
            }
        }
        self.overlay_until = until;
    }

    fn close_overlay(&mut self) {
        if let Some(closed) = self.overlay.take() {
            self.overlay_until = None;
            // The page under it comes back in the same region.
            self.mark_chrome();
            if closed == Overlay::Frontlight {
                self.save_device();
            }
        }
    }

    /// Saves new power settings at once: they're picked, not stepped.
    fn set_power(&mut self, power: Power) {
        if power != self.device.power {
            self.device_unsaved.note_power(self.device.power, power);
            self.device.power = power;
            self.save_device();
            self.mark(Refresh::Partial);
        }
    }

    fn set_display(&mut self, display: Display) {
        if display != self.device.display {
            self.device_unsaved.note_display(self.device.display, display);
            self.device.display = display;
            self.save_device();
        }
    }

    /// How often the firmware gives a screen change the full GC16.
    pub fn display(&self) -> Display {
        self.device.display
    }

    /// The frontlight as set; the firmware applies it when it changes.
    pub fn light(&self) -> Light {
        self.device.light
    }

    fn set_light(&mut self, light: Light) {
        let light = light.clamped();
        if light != self.device.light {
            self.device_unsaved.note_light(self.device.light, light);
            self.device.light = light;
            if self.overlay == Some(Overlay::Frontlight) {
                self.mark_overlay();
            } else {
                self.mark(Refresh::Partial);
            }
        }
    }

    /// Writes the device settings if they changed, unless they couldn't be
    /// read at start and still can't: then the file on the card is kept.
    fn save_device(&mut self) {
        let changed = self.device_unsaved;
        if changed == DeviceChanges::NONE || self.card_lent {
            return;
        }
        if !self.device_loaded {
            // Keep what the card holds, but for what was set since.
            let Ok(card) = Device::load(&mut self.storage) else { return };
            self.device = changed.merged(&self.device, card);
            self.device_loaded = true;
        }
        // A failed write tries again at the next change.
        if self.device.save(&mut self.storage).is_ok() {
            self.device_unsaved = DeviceChanges::NONE;
        }
    }

    fn save(&mut self, force: bool) {
        let now = self.now();
        if let Some(reader) = &mut self.reader {
            #[expect(clippy::let_underscore_must_use, reason = "A failed save keeps the position marked unsaved for the next try.")]
            let _ = reader.save(&mut self.storage, force, now);
        }
    }

    /// The reader's font engine: the family saved in the state, or the
    /// built-in one if that's unset or doesn't load. The saved files load
    /// directly; only if they fail does Kinda list the card's fonts to find
    /// the family again, and then saves its files.
    fn engine(&mut self) -> Rc<FontEngine> {
        if let Some(engine) = &self.engine {
            return engine.clone();
        }
        self.fonts_doubtful |= self.card_out;
        let engine = self.load_engine().unwrap_or_else(FontEngine::builtin);
        engine.set_render(self.render);
        let engine = Rc::new(engine);
        self.engine = Some(engine.clone());
        engine
    }

    fn load_engine(&mut self) -> Option<FontEngine> {
        let state = progress::load_state(&mut self.storage);
        let name = state.font.clone()?;
        if state.font_files.iter().any(Option::is_some) {
            let faces = state.font_files.map(|f| f.map(fonts::Source::Card));
            if let Ok(engine) = FontEngine::load(&mut self.storage, &fonts::Family { name: name.clone(), faces }) {
                return Some(engine);
            }
        } else if name == fonts::BUILTIN {
            return None;
        }
        let family = fonts::families(&mut self.storage).into_iter().find(|f| f.name == name)?;
        let engine = FontEngine::load(&mut self.storage, &family).ok()?;
        let files = card_files(&family);
        #[expect(clippy::let_underscore_must_use, reason = "Not fatal: the next start lists the card again.")]
        let _ = progress::update_state(&mut self.storage, |state| state.font_files = files);
        Some(engine)
    }

    /// The open book, if any.
    pub fn reader(&self) -> Option<&Reader> {
        self.reader.as_ref()
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            reader: self.reader.as_ref(),
            library: self.library.as_ref().map(Result::as_ref),
            library_page: &self.library_page,
            details: self.details.as_ref(),
            now: self.now(),
            clock_draft: self.clock_draft,
            shelf: &self.shelf,
            version: self.version,
            notice: &self.notice,
            notice_title: self.notice_title,
            ruled: &self.ruled,
            stats: self.stats.as_ref(),
            stats_error: self.stats_error,
            stats_books: &self.stats_books,
            pace: self.pace,
            status_bar: &self.status_bar,
            engine: self.engine.as_deref(),
            settings: &self.settings,
            families: &self.families,
            preview: self.preview,
            page: Page::Draw,
            power: self.device.power,
            display: self.device.display,
            controls: self.device.controls,
            dictionary: &self.dictionary,
            lookup: self.lookup.as_ref(),
            light: self.device.light,
            lock: self.lock.as_ref(),
            net: &self.net,
        }
    }

    /// The screen on top.
    pub fn screen(&self) -> Screen {
        *self.stack.last().expect("the stack always holds home")
    }

    /// Acts on one input event.
    pub fn handle(&mut self, event: Event) {
        // A press of POWER set to nothing isn't an input at all: a brush
        // against the key closes nothing and doesn't put off sleep.
        if event == Event::Key(Key::Power) && self.device.controls.power_press == Command::Nothing {
            return;
        }
        self.input_ms = self.clock_ms;
        // Any input ends a held - or +, also if the lift itself got lost.
        self.repeating = None;
        if event == Event::LongPressEnd {
            return;
        }
        if self.screen() == Screen::Lock {
            // Still awake after the lock screen (the power switch didn't
            // cut power): any input goes back to where Kinda was.
            self.stack.pop();
            self.lock = None;
            self.mark(Refresh::Screen);
            self.wait_for_restyle();
            return;
        }
        if self.net_busy() {
            return self.handle_net_busy(event);
        }
        // Not on a layout from the old font or size either.
        self.wait_for_restyle();
        if self.waiting.is_some() {
            return self.handle_loading(event);
        }
        self.handle_event(event);
        self.tidy_lookup();
        self.sync_session();
        self.wait_for_restyle();
    }

    fn handle_event(&mut self, event: Event) {
        if let Some(overlay) = self.overlay {
            // What Controls sets a hold or a press of POWER to: some
            // commands act on the overlay itself.
            let command = match event {
                Event::KeyHold(key) => self.device.controls.hold(key),
                Event::Key(Key::Power) => self.device.controls.press(Key::Power),
                Event::Key(_) | Event::Tap(_) | Event::LongPress(_) | Event::LongPressEnd | Event::Swipe(_) | Event::PullDown | Event::PullUp => None,
            };
            match (overlay, event) {
                (Overlay::LowBattery(_) | Overlay::Frontlight, Event::Tap(point)) => {
                    let mut frame = Frame::hit_test(point);
                    screens::overlay::build(&mut frame, overlay, self.device.light);
                    if let Some(action) = frame.hit() {
                        self.act(action);
                    }
                    return;
                }
                // A hold or a POWER press set to sleep does what holding
                // POWER does, over the dialog and the pull-down.
                (Overlay::LowBattery(_) | Overlay::Frontlight, _) if command == Some(Command::Sleep) => {
                    self.close_overlay();
                    self.sleep_wanted = true;
                    return;
                }
                // Any key closes the dialog, as its OK does.
                (Overlay::LowBattery(_), Event::Key(_)) => return self.close_overlay(),
                // Holding POWER still sleeps: low battery is when it's wanted most.
                (Overlay::LowBattery(_), Event::KeyHold(Key::Power)) => {
                    self.close_overlay();
                    self.sleep_wanted = true;
                    return;
                }
                (Overlay::LowBattery(_), _) => return,
                // The volume keys step the brightness; a swipe up closes.
                (Overlay::Frontlight, Event::Key(Key::VolumeUp)) => return self.act(Action::LightStep { warmth: false, delta: light::STEP as i8 }),
                (Overlay::Frontlight, Event::Key(Key::VolumeDown)) => return self.act(Action::LightStep { warmth: false, delta: -(light::STEP as i8) }),
                (Overlay::Frontlight, Event::Swipe(Swipe::Up) | Event::PullUp) => return self.close_overlay(),
                // One that opens the pull-down leaves it open; any other
                // closes it below and runs.
                (Overlay::Frontlight, _) if command == Some(Command::Frontlight) => return,
                (Overlay::Frontlight, Event::PullDown | Event::Swipe(_) | Event::LongPress(_)) => return,
                // A toast, or the pull-down on any other key: it goes, and
                // the input does what it does.
                _ => self.close_overlay(),
            }
        }
        match event {
            Event::Key(Key::Home) => self.home(),
            // In go to, the keys step the value: up and next add.
            Event::Key(Key::VolumeUp | Key::Next) if matches!(self.screen(), Screen::GoTo { .. }) => self.act(Action::GoStep(1)),
            Event::Key(Key::VolumeDown | Key::Prev) if matches!(self.screen(), Screen::GoTo { .. }) => self.act(Action::GoStep(-1)),
            Event::Key(Key::Boot) if matches!(self.screen(), Screen::GoTo { .. }) => self.act(Action::GoConfirm),
            // In the reader (and over its menu) the buttons do what Controls
            // says; lists keep their fixed paging below.
            Event::Key(key @ (Key::Prev | Key::Next | Key::VolumeUp | Key::VolumeDown)) if self.in_reader() => {
                if let Some(command) = self.device.controls.press(key) {
                    self.run(command);
                }
            }
            // BOOT has no fixed job outside go to: its press works anywhere
            // `run` allows.
            Event::Key(Key::Boot) => self.run(self.device.controls.boot_press),
            // A swipe up from the bottom edge opens the reader menu; over
            // the menu it does nothing; elsewhere it's a swipe up.
            Event::PullUp if self.screen() == Screen::Reader => self.act(Action::Menu(true)),
            Event::PullUp if self.screen() == Screen::ReaderMenu => {}
            Event::Key(Key::Prev | Key::VolumeUp) | Event::Swipe(Swipe::Right | Swipe::Down) => self.turn(-1),
            Event::Key(Key::Next | Key::VolumeDown) | Event::Swipe(Swipe::Left | Swipe::Up) | Event::PullUp => self.turn(1),
            Event::Tap(point) => {
                if let Some(action) = self.action_at(point) {
                    self.act(action);
                }
            }
            // A press of POWER works anywhere `run` allows too. Unless it's
            // set, it never gets here (see `handle`).
            Event::Key(Key::Power) => self.run(self.device.controls.power_press),
            Event::PullDown => self.show(Overlay::Frontlight, None),
            // Holding POWER sleeps. The other holds do what Controls says.
            Event::KeyHold(Key::Power) => self.sleep_wanted = true,
            Event::KeyHold(key) => {
                if let Some(command) = self.device.controls.hold(key) {
                    self.run(command);
                }
            }
            // Holding another word looks that one up; blank space does
            // nothing under the panel.
            Event::LongPress(point) if matches!(self.screen(), Screen::Lookup { .. }) => {
                self.hold_word(point);
            }
            // A long press on the reader page: the word there, or its touch
            // area's hold.
            Event::LongPress(point) if self.screen() == Screen::Reader => {
                if self.hold_word(point) {
                    return;
                }
                let controls = self.device.controls;
                if let Some(area) = controls.layout.area_at(SCREEN_SIZE, point) {
                    self.run(controls.get(Slot::Hold(area)));
                }
            }
            // A long press on a library book opens its details; a tap opens it.
            Event::LongPress(point) if matches!(self.screen(), Screen::Library { .. }) => {
                let mut frame = Frame::hit_test(point).with_battery(self.battery());
                screens::build(self.screen(), &self.ctx(), &mut frame);
                if let Some(Action::OpenBook(i)) = frame.hit() {
                    self.act(Action::Details(i));
                }
            }
            // Holding - or + steps now, and again until the finger lifts.
            Event::LongPress(point) if matches!(self.screen(), Screen::Typography { .. }) => {
                if let Some(Action::Step(which, delta)) = self.action_at(point) {
                    self.step_held(which, delta);
                }
            }
            // `handle` took the end of a long press.
            Event::LongPress(_) | Event::LongPressEnd => {}
        }
    }

    /// What a tap at `point` does on the screen shown.
    fn action_at(&self, point: Point) -> Option<Action> {
        let mut frame = Frame::hit_test(point).with_battery(self.battery());
        screens::build(self.screen(), &self.ctx(), &mut frame);
        // The Text darkness row appears when anti-aliasing turns on. Until a
        // frame has shown it, a tap there is one the user aimed at blank
        // space: dropped.
        frame.hit().filter(|action| self.darkness_row_drawn || !matches!(action, Action::Choose(Stepped::Darkness) | Action::Step(Stepped::Darkness, _)))
    }

    #[expect(clippy::too_many_lines, reason = "one arm per Action; splitting it is a change of its own")]
    fn act(&mut self, action: Action) {
        match action {
            Action::Open(screen) => self.open(screen),
            // The card has to come back first: the firmware sees to it.
            Action::Back if self.card_lent => self.drive_left = true,
            Action::Back => {
                if self.stack.len() > 1 {
                    // Closing go to uncovers the menu: a fast update; so does
                    // closing a picker or a dialog over what stays.
                    let closing = self.screen();
                    self.stack.pop();
                    // Typography opened from the reader menu goes straight
                    // back to the page.
                    if matches!(closing, Screen::Typography { .. }) && self.screen() == Screen::ReaderMenu {
                        self.stack.pop();
                    }
                    self.arrived();
                    match closing {
                        Screen::GoTo { .. } => self.mark_chrome(),
                        Screen::LibraryPick(_) | Screen::DeleteBook { .. } => self.mark(Refresh::Partial),
                        Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Typography { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::Toc { .. } | Screen::Library { .. } | Screen::Book { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => self.mark(Refresh::Screen),
                    }
                }
            }
            Action::Nothing => {}
            Action::CloseLookup => self.close_lookup(),
            Action::SimilarWord(i) => self.look_up_similar(i),
            Action::PickDictionary(i) => self.pick_dictionary(i),
            Action::CloseOverlay => self.close_overlay(),
            Action::SetLock(lock) => self.set_power(Power { lock, ..self.device.power }),
            Action::SetCoverFit(cover) => self.set_power(Power { cover, ..self.device.power }),
            Action::SetSleepAfter(sleep_after_min) => {
                self.set_power(Power { sleep_after_min, ..self.device.power });
                self.act(Action::Back);
            }
            Action::SetRefreshEvery(refresh_every) => {
                self.set_display(Display { refresh_every });
                self.act(Action::Back);
            }
            Action::SetControls(controls) => {
                if controls != self.device.controls {
                    self.device_unsaved.note_controls(self.device.controls, controls);
                    self.device.controls = controls;
                    self.save_device();
                }
                self.act(Action::Back);
            }
            Action::EditBar(edit) => self.edit_bar(edit),
            Action::StepClock(field, delta) => self.step_clock(field, delta),
            Action::SetClock => self.request_clock(),
            Action::Net(action) => self.act_net(action),
            Action::PullDown => self.show(Overlay::Frontlight, None),
            Action::LightToggle => self.set_light(Light { on: !self.device.light.on, ..self.device.light }),
            // Changing a value turns the light on: that's what the user wants to see.
            Action::LightStep { warmth, delta } => {
                let mut light = Light { on: true, ..self.device.light };
                let value = if warmth { &mut light.warmth } else { &mut light.brightness };
                *value = light::step(*value, delta);
                self.set_light(light);
            }
            Action::LightSet { warmth, value } => {
                let mut light = Light { on: true, ..self.device.light };
                *(if warmth { &mut light.warmth } else { &mut light.brightness }) = value;
                self.set_light(light);
            }
            Action::Run(command) => self.run(command),
            Action::PrevPage => self.turn(-1),
            Action::NextPage => self.turn(1),
            Action::Tab(page) => self.show_tab(page),
            Action::OpenBook(i) => {
                if let Some(path) = self.library_path(i) {
                    self.ask_book(path);
                }
            }
            Action::Details(i) => self.ask_details(i),
            Action::SetView(view) => self.change_library(|lib| lib.set_view(view)),
            Action::SetSort(sort) => self.change_library(|lib| lib.set_sort(sort)),
            Action::SetFolder(folder) => self.change_library(|lib| lib.set_folder(folder.map(usize::from))),
            Action::MarkFinished(i) => self.mark_book(i, true),
            Action::MarkUnread(i) => self.mark_book(i, false),
            Action::DeleteBook(i) => self.delete_book(i),
            Action::OpenRecent(i) => match self.shelf_book(i).map(|r| r.path.clone()) {
                Some(path) => self.ask_book(path),
                None => self.open(Screen::Library { page: 0 }),
            },
            // The menu opens and closes over the page with a fast update of
            // its own area (design rule 3).
            Action::Menu(true) => {
                if self.screen() == Screen::Reader {
                    self.push(Screen::ReaderMenu);
                    self.mark_chrome();
                }
            }
            Action::Menu(false) => {
                self.back_to_reader();
                self.mark_chrome();
            }
            Action::CloseBook => {
                while matches!(self.screen(), Screen::Reader | Screen::Lookup { .. } | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. }) {
                    self.stack.pop();
                }
                self.arrived();
                self.mark(Refresh::Clean);
            }
            Action::GoMode(mode) => {
                if let Screen::GoTo { mode: old, .. } = self.screen()
                    && old != mode
                {
                    let value = self.go_to_start(mode);
                    *self.stack.last_mut().expect("never empty") = Screen::GoTo { mode, value };
                    self.mark_chrome();
                }
            }
            Action::GoStep(delta) => {
                if let Screen::GoTo { mode, value } = self.screen() {
                    let max = self.go_to_max(mode);
                    let next = value.saturating_add_signed(delta).min(max);
                    if next != value {
                        *self.stack.last_mut().expect("never empty") = Screen::GoTo { mode, value: next };
                        self.mark_chrome();
                    }
                }
            }
            Action::GoConfirm => {
                if let Screen::GoTo { mode, value } = self.screen()
                    && value == self.go_to_start(mode)
                {
                    // Nothing changed: stay on this page, not the entry's start.
                    self.back_to_reader();
                    self.mark_chrome();
                    return;
                }
                if let Screen::GoTo { mode, value } = self.screen() {
                    self.move_in_book(Job::GoTo { mode, value }, |r| loading::go_to_is_slow(r, mode, value), |ui| ui.go_to(mode, value));
                }
            }
            Action::PickFont(i) => self.ask_font(i),
            Action::Choose(which) => self.choose(which),
            Action::Step(which, delta) => {
                self.step(which, delta);
            }
            Action::SetJustify(justify) => self.toggle_setting(Settings { justify, ..self.settings }),
            Action::SetBookFonts(book_fonts) => self.toggle_setting(Settings { book_fonts, ..self.settings }),
            Action::SetHyphenation(hyphenate) => self.toggle_setting(Settings { hyphenate, ..self.settings }),
            Action::SetHinting(hinting) => {
                self.set_render(Render { hinting, ..self.render });
            }
            Action::SetAntiAlias(antialias) => self.set_antialias(antialias),
            Action::SetRuled(ruled) => self.set_ruled(ruled),
            Action::SetGoal(minutes) => self.set_goal(minutes),
            Action::TocEntry(i) => self.move_in_book(Job::Toc(i), |r| r.toc_is_slow(usize::from(i)), |ui| ui.go_to_toc(i)),
        }
    }

    /// A typography panel tap that changes `settings`: saved at the next
    /// `persist`, and the book laid out again when it shows.
    fn toggle_setting(&mut self, settings: Settings) {
        if settings != self.settings {
            self.settings = settings;
            self.typography_unsaved = true;
            self.restyle = true;
            // The panel's preview is gray: a gray update.
            self.mark(Refresh::Screen);
        }
    }

    /// Uses `family` for the reader. The old fonts go first, so two
    /// families never fill the heap at once; if the new one fails, the old
    /// one loads again.
    fn pick_font(&mut self, family: &fonts::Family) {
        let old = self.engine().source().clone();
        if old.name == family.name {
            return;
        }
        let builtin = Rc::new(FontEngine::builtin());
        builtin.set_render(self.render);
        if let Some(reader) = &mut self.reader {
            reader.set_engine(builtin.clone());
        }
        self.engine = Some(builtin);
        match FontEngine::load(&mut self.storage, family) {
            Ok(engine) => {
                engine.set_render(self.render);
                self.engine = Some(Rc::new(engine));
                self.restyle = true;
                self.font_unsaved = Some((family.name.clone(), card_files(family)));
                self.save_typography();
            }
            Err(_) => {
                self.fonts_doubtful |= self.card_out;
                // Back to the family that was there: the same fonts, so the
                // book's layout still holds.
                let engine = Rc::new(FontEngine::load(&mut self.storage, &old).unwrap_or_else(|_| FontEngine::builtin()));
                engine.set_render(self.render);
                if let Some(reader) = &mut self.reader {
                    reader.set_engine(engine.clone());
                }
                // The new engine lacks the book's fonts until a restyle.
                self.restyle |= engine.family() != old.name || self.settings.book_fonts;
                self.engine = Some(engine);
                self.notice = String::from(s::FONT_FAILED);
                self.notice_title = s::CANT_LOAD_FONT;
                self.open(Screen::Notice);
            }
        }
    }

    /// Pops overlays and the contents down to the reader page.
    fn back_to_reader(&mut self) {
        if !self.stack.contains(&Screen::Reader) {
            return;
        }
        while self.screen() != Screen::Reader {
            self.stack.pop();
        }
    }

    /// After a jump in the book: back on the page, or say why not.
    fn after_jump(&mut self, result: Result<(), OpenError>) {
        self.back_to_reader();
        self.mark(Refresh::Screen);
        if let Err(e) = result {
            self.book_error(e);
        }
    }

    /// Where go to starts in `mode`: the current chapter or percent.
    fn go_to_start(&self, mode: GoMode) -> u16 {
        let Some(reader) = &self.reader else { return 0 };
        match mode {
            GoMode::Chapter if reader.book().toc().is_empty() => reader.position().chapter as u16,
            GoMode::Chapter => reader.toc_index().unwrap_or(0) as u16,
            GoMode::Percent => (reader.progress() * 100.0) as u16,
        }
    }

    /// The largest value go to takes in `mode`.
    fn go_to_max(&self, mode: GoMode) -> u16 {
        let Some(reader) = &self.reader else { return 0 };
        let book = reader.book();
        let count = if book.toc().is_empty() { book.chapter_count() } else { book.toc().len() };
        match mode {
            GoMode::Chapter => count.saturating_sub(1).min(usize::from(u16::MAX)) as u16,
            GoMode::Percent => 100,
        }
    }

    /// Puts `screen` on top, keeping the stack within `MAX_DEPTH`.
    fn push(&mut self, screen: Screen) {
        if self.stack.len() >= MAX_DEPTH {
            // Drop the oldest screen above home, but never the reader page:
            // going back to it must always work.
            if let Some(i) = (1..self.stack.len()).find(|&i| self.stack[i] != Screen::Reader) {
                self.stack.remove(i);
            }
        }
        self.stack.push(screen);
    }

    fn open(&mut self, screen: Screen) {
        // Going back leads to the page, not to the panel.
        self.close_lookup();
        // Go to and the contents start where the reader is; go to appears
        // over the menu with a fast update.
        let screen = match screen {
            Screen::GoTo { mode, .. } => {
                self.push(Screen::GoTo { mode, value: self.go_to_start(mode) });
                self.mark_chrome();
                return;
            }
            Screen::Toc { .. } => {
                let current = self.reader.as_ref().and_then(Reader::toc_index).unwrap_or(0);
                Screen::Toc { page: (current / TOC_ROWS) as u16 }
            }
            other @ (Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Typography { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_)) => other,
        };
        match screen {
            Screen::Library { .. } => {
                // The popup comes after the first draw, also on a return mid-index.
                self.library_page.popup = false;
                let recent = progress::load_state(&mut self.storage).recent;
                match &mut self.library {
                    Some(Ok(library)) => library.set_recent(recent),
                    _ => self.library = Some(Library::scan(&mut self.storage, recent)),
                }
            }
            // Pickers and dialogs come up over what's shown: a fast update.
            Screen::LibraryPick(_) | Screen::DeleteBook { .. } => {
                self.push(screen);
                self.mark(Refresh::Partial);
                return;
            }
            Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Typography { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::Book { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => {}
        }
        if screen == Screen::DateTime {
            self.start_clock_draft();
        }
        if matches!(screen, Screen::ReaderDefaults | Screen::Dictionary { .. }) {
            self.list_dictionaries();
            // For the name of the sync account.
            self.load_net();
        }
        if matches!(screen, Screen::StatusBar { .. }) {
            // Edits build on the card's config, so try a failed read again.
            self.load_status_bar();
        }
        let screen = match screen {
            Screen::Typography { .. } | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal => {
                self.engine();
                screen
            }
            // The card may have new fonts: list them each time, and open on
            // the page with the current family.
            Screen::Fonts { .. } => {
                let current = String::from(self.engine().family());
                self.families = fonts::families(&mut self.storage);
                let at = self.families.iter().position(|f| f.name == current).unwrap_or(0);
                Screen::Fonts { page: (at / FONT_ROWS) as u16 }
            }
            other @ (Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlKey(_) | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_)) => other,
        };
        self.push(screen);
        if matches!(screen, Screen::Net(_)) {
            if let Screen::Net(net::Page::Fonts { .. }) = screen {
                self.net.font_failed = None;
                self.list_fonts();
            }
            self.open_net();
        }
        if let Screen::Library { page } = screen {
            self.fill_library_page(page);
        }
        if let Screen::Stats { page } = screen {
            self.retry_stats();
            self.fill_stats_page(page);
        }
        self.mark(Refresh::Screen);
    }

    /// Opens the book at `path` where it was left, or says why it can't.
    fn open_book(&mut self, path: &str) {
        self.open_book_from(path, |storage| Book::open(storage, path));
    }

    /// `open_book`, with the book's file from `book`, called only if the
    /// book isn't the open one. `ask_book` has opened the file already, so
    /// before the old book is saved: safe, as opening one writes nothing.
    fn open_book_from(&mut self, path: &str, book: impl FnOnce(&mut S) -> Result<Book, OpenError>) {
        self.retry_stats();
        let same = self.reader.as_ref().is_some_and(|r| r.book().path == path);
        if !same {
            // Another book: close the old one's session first.
            self.close_session();
            self.flush();
            let engine = self.engine();
            let opened = book(&mut self.storage).and_then(|book| Reader::with_book(&mut self.storage, book, self.settings, engine));
            match opened {
                Ok(reader) => {
                    self.reader = Some(reader);
                    // Opened with the current font and size already.
                    self.restyle = false;
                }
                Err(e) => {
                    // The failed book may have taken the engine's book fonts:
                    // the open one loads its own again when it shows.
                    self.restyle |= self.reader.as_ref().is_some_and(Reader::fonts_lost);
                    self.notice_title = s::CANT_OPEN;
                    self.notice = String::from(match e {
                        OpenError::Storage(StorageError::NoCard) => s::NO_CARD,
                        OpenError::Storage(StorageError::NotFound) => s::BOOK_MISSING,
                        OpenError::Storage(StorageError::TooBig) => s::BOOK_TOO_BIG,
                        OpenError::Storage(StorageError::Io) => s::CARD_ERROR,
                        OpenError::Format(why) => why,
                    });
                    self.open(Screen::Notice);
                    return;
                }
            }
        }
        // One reader on the stack: opening a book from the library over the
        // menu replaces the old reader and everything above it.
        if let Some(i) = self.stack.iter().position(|&s| s == Screen::Reader) {
            self.stack.truncate(i);
        }
        self.open(Screen::Reader);
    }

    /// After going back or home: home shows fresh progress.
    fn arrived(&mut self) {
        match self.screen() {
            Screen::Home => {
                self.flush();
                self.load_recent();
            }
            // Back from a book or its details: statuses may have changed.
            Screen::Library { page } => {
                self.flush();
                self.fill_library_page(page);
            }
            Screen::Book { book } => {
                self.flush();
                self.details = self.details_of(book);
            }
            Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Typography { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::LibraryPick(_) | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => {}
        }
    }

    fn home(&mut self) {
        // As going back: the card has to come back first.
        if self.card_lent {
            self.drive_left = true;
            return;
        }
        let home = Screen::Home;
        if self.stack != [home] {
            // Also from a screen opened over the page: its ghost is still there.
            let from_book = self.stack.contains(&Screen::Reader);
            self.stack.clear();
            self.stack.push(home);
            self.arrived();
            self.mark(if from_book { Refresh::Clean } else { Refresh::Screen });
        }
    }

    /// Whether the reader page, or its menu over it, shows.
    fn in_reader(&self) -> bool {
        matches!(self.screen(), Screen::Reader | Screen::ReaderMenu)
    }

    /// Does what an input is set to. Navigation works in the reader only,
    /// and the menu command only there; home, the frontlight and sleep work
    /// on every screen.
    fn run(&mut self, command: Command) {
        let in_reader = self.in_reader();
        match command {
            Command::PrevPage if in_reader => self.turn(-1),
            Command::NextPage if in_reader => self.turn(1),
            Command::PrevChapter if in_reader => self.ask_chapter(false),
            Command::NextChapter if in_reader => self.ask_chapter(true),
            Command::PrevPage | Command::NextPage | Command::PrevChapter | Command::NextChapter | Command::Nothing => {}
            Command::Home => self.home(),
            Command::ReaderMenu => match self.screen() {
                Screen::Reader => self.act(Action::Menu(true)),
                Screen::ReaderMenu => self.act(Action::Menu(false)),
                Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::Dictionary { .. } | Screen::Lookup { .. } | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::StatusAdd { .. } | Screen::Typography { .. } | Screen::Fonts { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::Stats { .. } | Screen::StatsGoal | Screen::GoTo { .. } | Screen::Toc { .. } | Screen::Library { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => {}
            },
            Command::Frontlight => self.show(Overlay::Frontlight, None),
            Command::Sleep => self.sleep_wanted = true,
        }
    }

    /// The keys with both a press and a hold on this screen, for
    /// `Gestures::set_holds`: those act on release. A navigation or menu
    /// hold does nothing outside the reader, so there the button keeps
    /// acting the moment it goes down. POWER always has its hold, so it's
    /// in the set when its press does something. The firmware and the sim
    /// pass the set on whenever it changes.
    pub fn hold_keys(&self) -> KeySet {
        let controls = &self.device.controls;
        let buttons = if self.in_reader() { controls.hold_keys() } else { self.hold_keys_anywhere() };
        if controls.power_press == Command::Nothing { buttons } else { buttons.with(Key::Power) }
    }

    /// The buttons whose hold works off the reader too.
    fn hold_keys_anywhere(&self) -> KeySet {
        let controls = &self.device.controls;
        Key::ALL.into_iter().filter(|&key| controls.hold_keys().contains(key) && controls.hold(key).is_some_and(Command::works_anywhere)).fold(KeySet::EMPTY, KeySet::with)
    }

    fn ask_chapter(&mut self, forward: bool) {
        self.move_in_book(Job::Chapter { forward }, |r| r.jump_is_slow(forward), |ui| ui.jump_chapter(forward));
    }

    /// Jumps a chapter forward or back. On the page it shows like a page
    /// turn: the same drive, and the look is unchanged, so a page drawn
    /// ahead for another place is still usable. Over the menu a jump closes
    /// it, as go to does. At the book's first or last chapter nothing changes.
    fn jump_chapter(&mut self, forward: bool) {
        let from_page = self.screen() == Screen::Reader;
        let Some(reader) = &mut self.reader else { return };
        match reader.jump_chapter(&mut self.storage, forward) {
            Ok(false) => {}
            Ok(true) if from_page => {
                let refresh = self.turn_refresh();
                self.mark_same_style(refresh);
            }
            Ok(true) => self.after_jump(Ok(())),
            Err(e) => self.after_jump(Err(e)),
        }
    }

    /// Turns the book's page forward or back.
    fn turn_page(&mut self, forward: bool) {
        let now = self.now();
        let Some(reader) = &mut self.reader else { return };
        match reader.turn(&mut self.storage, forward) {
            Ok(true) => {
                self.note_turn(now, forward);
                // Same look: the page key tells pages apart.
                let refresh = self.turn_refresh();
                self.mark_same_style(refresh);
            }
            Ok(false) => {}
            Err(e) => self.book_error(e),
        }
    }

    /// Turns the page by `delta`, staying within the screen's pages.
    fn turn(&mut self, delta: i8) {
        let screen = self.screen();
        match screen {
            Screen::Reader => {
                let forward = delta > 0;
                self.move_in_book(Job::Turn { forward }, |r| r.turn_is_slow(forward), |ui| ui.turn_page(forward));
                return;
            }
            // The indexing popup is modal: keys don't page under it either.
            Screen::Library { .. } if self.library_page.popup => return,
            Screen::Library { page } => {
                let pages = self.library_pages();
                let next = page.saturating_add_signed(i16::from(delta)).min(pages - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Library { page: next };
                    self.fill_library_page(next);
                    self.mark(Refresh::Screen);
                }
                return;
            }
            Screen::Fonts { page } => {
                let pages = self.families.len().div_ceil(FONT_ROWS).max(1) as u16;
                let next = page.saturating_add_signed(i16::from(delta)).min(pages - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Fonts { page: next };
                    self.mark(Refresh::Screen);
                }
                return;
            }
            Screen::Stats { page } => {
                let next = page.saturating_add_signed(i16::from(delta)).min(self.stats_pages() - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Stats { page: next };
                    self.fill_stats_page(next);
                    self.mark(Refresh::Screen);
                }
                return;
            }
            Screen::Net(net::Page::Wifi { page }) => return self.turn_net(page, delta),
            Screen::Net(net::Page::Fonts { get, page }) => return self.show_fonts(get, page.saturating_add_signed(delta)),
            Screen::Toc { page } => {
                let entries = self.reader.as_ref().map_or(0, |r| r.book().toc().len());
                let pages = entries.div_ceil(TOC_ROWS).max(1) as u16;
                let next = page.saturating_add_signed(i16::from(delta)).min(pages - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Toc { page: next };
                    self.mark(Refresh::Screen);
                }
                return;
            }
            Screen::StatusAdd { slot, page } => {
                let pages = screens::status_add_pages(&self.status_bar, slot);
                let next = page.saturating_add_signed(delta).min(pages - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::StatusAdd { slot, page: next };
                    self.mark(Refresh::Screen);
                }
                return;
            }
            // The entry's pages, not the book's.
            Screen::Lookup { number, page } => {
                let last = u16::try_from(self.lookup_pages().saturating_sub(1)).unwrap_or(u16::MAX);
                let next = page.saturating_add_signed(i16::from(delta)).min(last);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Lookup { number, page: next };
                    self.mark_chrome();
                }
                return;
            }
            Screen::Dictionary { page } => {
                let next = page.saturating_add_signed(delta).min(screens::lookup::dictionary_pages(&self.dictionary) - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Dictionary { page: next };
                    self.mark(Refresh::Screen);
                }
                return;
            }
            // Page keys over the menu close it and turn the page.
            Screen::ReaderMenu => {
                self.back_to_reader();
                self.mark_chrome();
                self.turn(delta);
                return;
            }
            Screen::Home | Screen::Files | Screen::UsbDrive(_) | Screen::Settings | Screen::About | Screen::ReaderDefaults | Screen::StatusBar { .. } | Screen::StatusSlot(_) | Screen::StatusItem { .. } | Screen::StatusWidth { .. } | Screen::Typography { .. } | Screen::ControlKey(_) | Screen::RuledLines | Screen::StatsGoal | Screen::GoTo { .. } | Screen::LibraryPick(_) | Screen::Book { .. } | Screen::DeleteBook { .. } | Screen::Notice | Screen::Power | Screen::SleepAfter | Screen::Display | Screen::RefreshEvery | Screen::DateTime | Screen::Controls { .. } | Screen::ControlPick(_) | Screen::Lock | Screen::Net(_) | Screen::Stub(_) => {}
        }
        self.show_tab(screen.page().saturating_add_signed(delta));
    }

    /// Shows tab `page` of a settings screen, or its last one.
    fn show_tab(&mut self, page: u8) {
        let screen = self.screen();
        let page = page.min(screen.pages() - 1);
        if page != screen.page() {
            *self.stack.last_mut().expect("never empty") = screen.with_page(page);
            // A new page is a new screen: pages differ in gray chrome (home's
            // covers and heatmap, the button group's light separators).
            self.mark(Refresh::Screen);
        }
    }

    /// Something changed that `refresh` shows. It may change how the
    /// reader page looks, so a page drawn ahead is stale (see `style`).
    fn mark(&mut self, refresh: Refresh) {
        self.style = self.style.wrapping_add(1);
        if refresh != Refresh::Partial {
            // A whole-screen update brings grays, so the sample may have them.
            self.preview = Preview::AsSet;
        }
        self.mark_same_style(refresh);
    }

    /// `mark` for a change that leaves the reader page's look alone: a
    /// page turn, a battery reading (`prerender` keys on it), the menu, go
    /// to and overlays, which draw over the page.
    fn mark_same_style(&mut self, refresh: Refresh) {
        self.dirty = Some(self.dirty.map_or(refresh, |d| d.max(refresh)));
        self.overlay_only = false;
        self.page_kept = false;
    }

    /// Only what goes over the reader's page changed (the menu, go to, an
    /// overlay): the next render keeps the page from the last frame and
    /// draws it again only in the rows the last frame covered and this one
    /// doesn't. Elsewhere it draws the whole screen, as `mark` does.
    fn mark_chrome(&mut self) {
        self.mark_chrome_as(Refresh::Partial);
    }

    /// `mark_chrome`, shown with `refresh`: `Partial` or `LookupClosed`.
    fn mark_chrome_as(&mut self, refresh: Refresh) {
        let kept = self.dirty.is_none() || self.page_kept;
        self.mark_same_style(refresh);
        self.page_kept = kept;
    }

    /// The rows the screen's chrome and the overlay cover now, from dry
    /// runs. `None` if the screen doesn't show the reader's page.
    fn covered(&self) -> Option<Covered> {
        let screen = self.screen();
        if !matches!(screen, Screen::Reader | Screen::Lookup { .. } | Screen::ReaderMenu | Screen::GoTo { .. }) || self.reader.is_none() {
            return None;
        }
        let mut chrome = Touched::default();
        screens::build(screen, &Ctx { page: Page::Kept, ..self.ctx() }, &mut Frame::over(&mut chrome));
        let mut overlay = Touched::default();
        if let Some(open) = self.overlay {
            screens::overlay::build(&mut Frame::over(&mut overlay), open, self.device.light);
        }
        let mut marks = Rows::default();
        if let Some(lookup) = self.lookup.as_ref().filter(|_| matches!(screen, Screen::Lookup { .. })) {
            lookup.marks.boxes.iter().for_each(|b| marks.add(b.rows()));
        }
        Some(Covered { chrome: chrome.0, overlay: overlay.0, marks })
    }

    /// Only the overlay's own content changed: the next render draws the
    /// overlay over the last frame, not the screen under it again (on the
    /// reader that's a page of rasterizing per slider tap).
    fn mark_overlay(&mut self) {
        let only = self.dirty.is_none() || self.overlay_only;
        self.mark_same_style(Refresh::Partial);
        self.overlay_only = only;
    }

    /// Draws the screen if anything changed since the last call, and says
    /// how the panel should show it. `None`: nothing to show. Call it with
    /// the target it drew on last: a change inside an overlay draws only the
    /// overlay, which covers its whole area, over that frame, and so does
    /// the "Loading" popup.
    pub fn render<D: DrawTarget<Color = Gray4>>(&mut self, target: &mut D) -> Result<Option<Refresh>, D::Error> {
        if self.dirty.is_some() {
            // The page as it is now can't be drawn: its layout is from the
            // old font or size.
            self.wait_for_restyle();
        }
        let Some(refresh) = self.dirty.take() else { return Ok(None) };
        self.overlay_drawn = self.overlay;
        self.transfer_drawn();
        if let Some(note) = self.loading() {
            let drawn = self.render_loading(target, note);
            if drawn.is_err() {
                // The job waits for its popup: draw it again next time.
                self.dirty = Some(refresh);
            }
            return drawn.map(Some);
        }
        self.clock_drawn = self.bar_clock();
        let battery = self.battery();
        let overlay_only = core::mem::take(&mut self.overlay_only) && self.overlay.is_some();
        let kept = core::mem::take(&mut self.page_kept);
        let screen = self.screen();
        let covered = self.covered();
        // With the page kept, it's drawn again in the rows the last frame's
        // chrome or overlay covered and this frame's chrome doesn't. The
        // chrome of these screens (the menu's bars, go to's dialog) paints
        // the same pixels in each row it shares with another, so a row both
        // cover needs nothing.
        let uncovered = match (kept, &self.drawn, &covered) {
            (true, Some(last), Some(now)) => Some(last.chrome.and_not(&now.chrome).or(&last.overlay).or(&last.marks)),
            _ => None,
        };
        if overlay_only {
        } else if let Some(rows) = uncovered {
            // The page again in those rows, then what goes over it.
            for run in rows.runs() {
                // At most the screen's height.
                let height = u32::try_from(run.len()).unwrap_or(0);
                let strip = Rectangle::new(Point::new(0, run.start), Size::new(SCREEN_SIZE.width, height));
                let mut clipped = target.clipped(&strip);
                let mut frame = Frame::over(&mut clipped).with_battery(battery);
                frame.paint(|t| t.clear(PAPER));
                screens::build(screen, &self.ctx(), &mut frame);
                frame.finish()?;
            }
            let mut frame = Frame::over(target).with_battery(battery);
            screens::build(screen, &Ctx { page: Page::Kept, ..self.ctx() }, &mut frame);
            frame.finish()?;
        } else {
            let clock = self.now().and_then(DateTime::from_timestamp);
            let mut frame = Frame::draw(target).with_battery(battery).with_clock(clock).with_wifi(self.net_connected());
            screens::build(screen, &self.ctx(), &mut frame);
            frame.finish()?;
        }
        self.drawn = covered;
        // Only now: a draw that failed above showed nothing.
        self.darkness_row_drawn = self.render.antialias;
        if let Some(overlay) = self.overlay {
            let mut frame = Frame::over(target).with_battery(battery);
            screens::overlay::build(&mut frame, overlay, self.device.light);
            frame.finish()?;
        }
        Ok(Some(refresh))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use embedded_graphics::prelude::Point;

    use super::*;
    use crate::reader::Position;
    use crate::controls::{Area, Button, LAYOUTS, Layout, Side as AreaSide};
    use crate::{storage::MemStorage, view::NullTarget};

    type Ui = super::Ui<MemStorage>;

    pub(super) fn new() -> Ui {
        Ui::new(MemStorage::default())
    }

    pub(super) fn tap(ui: &mut Ui, x: i32, y: i32) {
        ui.handle(Event::Tap(Point::new(x, y)));
    }

    /// Draws, runs the job behind a "Loading" popup if one is up, and draws
    /// its result. Returns the last update.
    pub(super) fn rendered(ui: &mut Ui) -> Option<Refresh> {
        let Ok(r) = ui.render(&mut NullTarget);
        if ui.loading().is_none() {
            return r;
        }
        assert!(ui.work(), "the popup is drawn: the job runs");
        rendered(ui)
    }

    #[test]
    fn loads_the_saved_font_and_remembers_its_files() {
        let inter: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
        let state = br#"{"recent":[],"font":"Inter"}"#;
        let mut ui = Ui::new(MemStorage::with(&[("/.kinda/fonts/Inter/I.ttf", inter), ("/.kinda/state.json", state)]));
        assert_eq!(ui.engine().family(), "Inter");
        let saved = progress::load_state(&mut ui.storage);
        assert_eq!(saved.font_files[0].as_deref(), Some("/.kinda/fonts/Inter/I.ttf"));
        // Next start: the saved files load without listing the card, so a
        // file moved out of the fonts folder still loads from its path.
        let mut storage = MemStorage::default();
        storage.files.insert(String::from("/elsewhere.ttf"), inter.to_vec());
        let moved = br#"{"font":"Inter","font_files":["/elsewhere.ttf",null,null,null]}"#;
        storage.files.insert(String::from("/.kinda/state.json"), moved.to_vec());
        assert_eq!(Ui::new(storage).engine().family(), "Inter");
        // A family that's gone: the built-in one.
        let gone = br#"{"font":"Gone","font_files":["/gone.ttf",null,null,null]}"#;
        let mut ui = Ui::new(MemStorage::with(&[("/.kinda/state.json", gone)]));
        assert_eq!(ui.engine().family(), fonts::BUILTIN);
    }

    #[test]
    fn starts_on_home_and_draws_once() {
        let mut ui = new();
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn settings_row_opens_settings_and_back_returns() {
        let mut ui = new();
        tap(&mut ui, 150, 1165);
        assert_eq!(ui.screen(), Screen::Settings);
        tap(&mut ui, 40, 90); // the header's back button
        assert_eq!(ui.screen(), Screen::Home);
    }

    #[test]
    fn home_key_goes_home_from_anywhere() {
        let mut ui = new();
        tap(&mut ui, 150, 1165); // Settings
        tap(&mut ui, 300, 2 + 48 + 96 + 120 + 60); // Reader defaults
        assert_eq!(ui.screen(), Screen::ReaderDefaults);
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Home));
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        // Already home: nothing to redraw.
        ui.handle(Event::Key(Key::Home));
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn more_opens_files_and_back_returns_home() {
        let mut ui = new();
        // Home is one page: keys and swipes don't leave it.
        ui.handle(Event::Key(Key::Next));
        ui.handle(Event::Swipe(Swipe::Up));
        assert_eq!(ui.screen(), Screen::Home);
        tap(&mut ui, 640, 1165); // "..."
        assert_eq!(ui.screen(), Screen::Files);
        tap(&mut ui, 40, 1165); // no Settings on Files: nothing there
        assert_eq!(ui.screen(), Screen::Files);
        tap(&mut ui, 640, 1165); // the "<" where "..." was
        assert_eq!(ui.screen(), Screen::Home);
        tap(&mut ui, 640, 1165);
        tap(&mut ui, 300, 2 + 48 + 96 + 60); // File browser
        assert_eq!(ui.screen(), Screen::Stub(Stub::FileBrowser));
        tap(&mut ui, 40, 90);
        assert_eq!(ui.screen(), Screen::Files);
        tap(&mut ui, 40, 90); // the header's back button
        assert_eq!(ui.screen(), Screen::Home);
    }

    /// A card of `n` text books, `/b00.txt` up.
    fn books(n: usize) -> Ui {
        let mut storage = MemStorage::default();
        for i in 0..n {
            storage.files.insert(alloc::format!("/b{i:02}.txt"), b"Chapter 1\n\nWords.".to_vec());
        }
        Ui::new(storage)
    }

    /// Where on home a tap does `action`, if anywhere.
    fn home_point(ui: &Ui, action: Action) -> Option<Point> {
        point_of(ui, Screen::Home, action)
    }

    /// Where on `screen` a tap does `action`, if anywhere: a point inside
    /// each 24 px cell, so a 104 px cover can't hide between them.
    fn point_of(ui: &Ui, screen: Screen, action: Action) -> Option<Point> {
        (0..crate::SCREEN_SIZE.height as i32).step_by(24).flat_map(|y| (0..crate::SCREEN_SIZE.width as i32).step_by(24).map(move |x| Point::new(x + 12, y + 12))).find(|&p| {
            let mut frame = Frame::hit_test(p);
            screens::build(screen, &ui.ctx(), &mut frame);
            frame.hit() == Some(action)
        })
    }

    fn row_paths(ui: &Ui) -> Vec<&str> {
        ui.shelf.row.iter().map(|r| r.path.as_str()).collect()
    }

    #[test]
    fn home_fills_its_library_row_from_the_card() {
        // (books on the card, books in the row, the tile's count)
        for (n, shown, more) in [(0, 0, 0), (1, 1, 0), (5, 5, 0), (6, 4, 2), (40, 4, 36)] {
            let ui = books(n);
            let state = if n == 0 { RowState::NoBooks } else { RowState::Books };
            assert_eq!((ui.shelf.row.len(), ui.shelf.more, ui.shelf.state), (shown, more, state), "{n} books");
            assert!(ui.shelf.current.is_none());
            // The fifth slot: the tile when there's a count (it opens the
            // library), else the fifth book, else nothing.
            let Some(first) = home_point(&ui, Action::OpenRecent(1)) else { continue };
            let mut frame = Frame::hit_test(Point::new(crate::view::LEFT + 4 * 128 + 52, first.y));
            screens::build(Screen::Home, &ui.ctx(), &mut frame);
            let fifth = if more > 0 { Some(Action::Open(Screen::Library { page: 0 })) } else { (shown == 5).then_some(Action::OpenRecent(5)) };
            assert_eq!(frame.hit(), fifth, "{n} books");
        }
    }

    #[test]
    fn the_row_says_why_it_has_no_books() {
        let mut ui = books(1);
        ui.open_book("/b00.txt");
        ui.home();
        assert_eq!((ui.shelf.row.len(), ui.shelf.state), (0, RowState::OnlyCurrent));
        let ui = super::Ui::new(NoCard);
        assert_eq!((ui.shelf.row.len(), ui.shelf.state), (0, RowState::NoCard));
        // The note opens the library, which says more. With no book read,
        // the row sits under the 560 px "Pick a book" area and the heading.
        let mut frame = Frame::hit_test(Point::new(300, 2 + 48 + 560 + 64 + 78));
        screens::build(Screen::Home, &ui.ctx(), &mut frame);
        assert_eq!(frame.hit(), Some(Action::Open(Screen::Library { page: 0 })));
    }

    /// A card slot with no card in it.
    struct NoCard;

    impl Storage for NoCard {
        fn books(&mut self) -> Result<Vec<String>, StorageError> {
            Err(StorageError::NoCard)
        }
        fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
            Err(StorageError::NoCard)
        }
        fn files(&mut self, _: &str, _: fn(&str) -> bool, _: usize) -> Result<Vec<String>, StorageError> {
            Err(StorageError::NoCard)
        }
        fn remove(&mut self, _: &str) -> Result<(), StorageError> {
            Err(StorageError::NoCard)
        }
        fn size(&mut self, _: &str) -> Result<u64, StorageError> {
            Err(StorageError::NoCard)
        }
        fn read_at(&mut self, _: &str, _: u64, _: &mut [u8]) -> Result<usize, StorageError> {
            Err(StorageError::NoCard)
        }
        fn write(&mut self, _: &str, _: &[u8]) -> Result<(), StorageError> {
            Err(StorageError::NoCard)
        }
    }

    #[test]
    fn home_never_decodes_a_row_cover_and_the_library_makes_it() {
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED)]));
        // Not indexed yet: a placeholder card, not a decode on the way home.
        assert_eq!(ui.shelf.row.len(), 1);
        assert!(ui.shelf.row[0].cover.is_none());
        assert!(!ui.storage.files.keys().any(|k| k.starts_with("/.kinda/covers")), "nothing decoded");
        // The library indexes it, row size included; home then reads it.
        ui.act(Action::Open(Screen::Library { page: 0 }));
        let mut ms = 0;
        while ui.deadline().is_some_and(|d| d <= ms) {
            ui.tick(ms);
            ui.work();
            ms += 20;
        }
        ui.home();
        assert!(ui.shelf.row[0].cover.is_some());
        // After reading another book, the row still reads covers from the cache.
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED), ("/b.epub", PNG_BOOK), ("/c.epub", COVERED)]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        let mut ms = 0;
        while ui.deadline().is_some_and(|d| d <= ms) {
            ui.tick(ms);
            ui.work();
            ms += 20;
        }
        ui.open_book("/c.epub");
        ui.home();
        assert_eq!(ui.shelf.row.iter().map(|r| (r.path.as_str(), r.cover.is_some())).collect::<Vec<_>>(), [("/a.epub", true), ("/b.epub", true)]);
    }

    #[test]
    fn every_cover_in_the_library_row_opens_its_book() {
        let mut ui = books(7);
        ui.open_book("/b03.txt");
        ui.home();
        assert_eq!(ui.shelf.current.as_ref().map(|r| r.path.as_str()), Some("/b03.txt"));
        // The current book stays out of the row; the tile counts what's left.
        assert_eq!((row_paths(&ui), ui.shelf.more), (alloc::vec!["/b00.txt", "/b01.txt", "/b02.txt", "/b04.txt"], 2));
        let paths: Vec<String> = ui.shelf.row.iter().map(|r| r.path.clone()).collect();
        for (i, path) in paths.iter().enumerate() {
            let at = home_point(&ui, Action::OpenRecent(i as u8 + 1)).expect("each cover is tappable");
            ui.handle(Event::Tap(at));
            rendered(&mut ui);
            assert_eq!((ui.screen(), ui.reader().map(|r| r.book().path.as_str())), (Screen::Reader, Some(path.as_str())));
            ui.home();
        }
        // Opened most recently first: the last one is now the current book.
        assert_eq!(ui.shelf.current.as_ref().map(|r| r.path.as_str()), Some("/b04.txt"));
        assert_eq!(row_paths(&ui), ["/b02.txt", "/b01.txt", "/b00.txt", "/b03.txt"]);
    }

    #[test]
    fn about_shows_the_version_it_is_given_and_no_battery() {
        let mut ui = new();
        ui.act(Action::Open(Screen::Settings));
        let row = point_of(&ui, Screen::Settings, Action::Open(Screen::About)).expect("Settings has an About row");
        ui.handle(Event::Tap(row));
        assert_eq!(ui.screen(), Screen::About);
        let draw = |version: &'static str, percent: u8| {
            let mut ui = new();
            ui.set_version(version);
            ui.set_battery(battery(percent, false));
            ui.act(Action::Open(Screen::About));
            full_frame(&ui).0
        };
        let rows_below_strip = 48 * crate::SCREEN_SIZE.width as usize;
        let (a, b) = (draw("0.1.1", 82), draw("0.1.1", 15));
        // Only the system strip shows the battery.
        assert_ne!(a, b);
        assert_eq!(a.get(rows_below_strip..), b.get(rows_below_strip..), "About's own rows show no battery");
        assert_ne!(a, draw("9.9.9", 82), "the version shows");
        let facts = screens::about_facts(Some("0.1.1"));
        assert_eq!(facts.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>(), [(s::FIRMWARE, "Kinda 0.1.1"), (s::DEVICE, s::DEVICE_NAME)]);
    }

    #[test]
    fn page_turns_redraw_the_screen() {
        let mut ui = new();
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        rendered(&mut ui);
        ui.handle(Event::Key(Key::VolumeDown));
        assert_eq!(ui.screen(), Screen::StatusBar { page: 1 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
    }

    /// A TXT book with 12 chapters, open on the reader page.
    pub(super) fn reading() -> Ui {
        reading_with(&[])
    }

    /// `reading()` with more files on the card.
    pub(super) fn reading_with(files: &[(&str, &[u8])]) -> Ui {
        use alloc::{format, string::String};
        let mut text = String::new();
        for c in 1..=12 {
            text.push_str(&format!("Chapter {c}\n\n{}\n\n", "Words of the chapter go on for a while here. ".repeat(80)));
        }
        let mut storage = MemStorage::with(files);
        storage.files.insert(String::from("/b.txt"), text.into_bytes());
        let mut ui = Ui::new(storage);
        ui.open_book("/b.txt");
        assert_eq!(ui.screen(), Screen::Reader);
        rendered(&mut ui);
        ui
    }

    #[test]
    fn size_steps_apply_to_the_book_once_its_page_shows() {
        let mut ui = reading();
        let pages = ui.reader().unwrap().page_in_chapter().1;
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Choose(Stepped::Size));
        rendered(&mut ui);
        for _ in 0..8 {
            ui.act(Action::Step(Stepped::Size, 1));
        }
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(ui.settings.size, 40);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).size, None, "not saved while stepping");
        assert_eq!(ui.reader().unwrap().page_in_chapter().1, pages, "not laid out while stepping");
        ui.act(Action::Back); // straight to the page
        assert_eq!(ui.screen(), Screen::Reader);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).size, Some(40));
        rendered(&mut ui);
        assert!(ui.reader().unwrap().page_in_chapter().1 > pages, "laid out at 40 px");
        // The size stays within 24 to 64 px.
        for _ in 0..40 {
            ui.act(Action::Step(Stepped::Size, 1));
        }
        assert_eq!(ui.settings.size, 64);
        // And comes back at the next start.
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).settings.size, 40);
    }

    #[test]
    fn line_spacing_steps_lays_out_on_leaving_and_is_saved() {
        let mut ui = reading();
        let pages = ui.reader().unwrap().page_in_chapter().1;
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Choose(Stepped::LineSpacing));
        rendered(&mut ui);
        for _ in 0..3 {
            ui.act(Action::Step(Stepped::LineSpacing, 10));
        }
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial), "black and white, like the size");
        assert_eq!(ui.settings.line_height, 180);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).line_height, None, "not saved while stepping");
        ui.act(Action::Back); // straight to the page
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).line_height, Some(180));
        rendered(&mut ui);
        assert!(ui.reader().unwrap().page_in_chapter().1 > pages, "laid out with taller lines");
        // It stays within 1.2 to 2.
        for _ in 0..20 {
            ui.act(Action::Step(Stepped::LineSpacing, -10));
        }
        assert_eq!(ui.settings.line_height, 120);
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).settings.line_height, 180, "restored at the next start");
    }

    #[test]
    fn alignment_is_set_saved_and_lays_out_again() {
        let mut ui = reading();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(1)));
        rendered(&mut ui);
        // The Left button: the first row of the Layout tab, under the preview.
        tap(&mut ui, 466, panel_row(0));
        assert!(!ui.settings.justify);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert!(ui.restyle, "the book is laid out again when it shows");
        ui.act(Action::Back);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).justify, Some(false));
        let storage = core::mem::take(&mut ui.storage);
        assert!(!Ui::new(storage).settings.justify, "restored at the next start");
    }

    #[test]
    fn book_fonts_toggle_is_saved_and_loads_the_books_fonts() {
        let mut ui = reading_with(&[("/f.epub", include_bytes!("reader/testdata/fonts.epub"))]);
        ui.open_book("/f.epub");
        rendered(&mut ui);
        assert_eq!(ui.reader().unwrap().font_bytes(), 0, "off by default");
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(2)));
        rendered(&mut ui);
        // Book fonts: row 2 of the Features tab.
        tap(&mut ui, 300, panel_row(1));
        assert!(ui.settings.book_fonts);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        ui.act(Action::Back);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).book_fonts, Some(true));
        rendered(&mut ui);
        assert!(ui.reader().unwrap().font_bytes() > 0, "laid out in the book's fonts once its page shows");
        let storage = core::mem::take(&mut ui.storage);
        assert!(Ui::new(storage).settings.book_fonts, "restored at the next start");
    }

    /// The reader with `book`'s fonts and Book fonts on, `book` open.
    fn reading_fonts(files: &[(&str, &[u8])], book: &str) -> Ui {
        let mut ui = reading_with(files);
        ui.act(Action::SetBookFonts(true));
        ui.open_book(book);
        rendered(&mut ui);
        assert!(ui.reader().unwrap().font_bytes() > 0);
        ui
    }

    const FONTS_EPUB: &[u8] = include_bytes!("reader/testdata/fonts.epub");

    #[test]
    fn hyphenation_toggle_is_saved_and_lays_out_again() {
        let mut ui = reading();
        assert!(ui.settings.hyphenate, "on by default");
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(2)));
        rendered(&mut ui);
        // Hyphenation: row 1 of the Features tab.
        tap(&mut ui, 300, panel_row(0));
        assert!(!ui.settings.hyphenate);
        assert!(ui.restyle);
        ui.act(Action::Back);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).hyphenation, Some(false));
        let storage = core::mem::take(&mut ui.storage);
        assert!(!Ui::new(storage).settings.hyphenate, "restored at the next start");
    }

    #[test]
    fn a_book_opened_with_book_fonts_off_never_draws_in_the_last_books_fonts() {
        let files: [(&str, &[u8]); 2] = [("/a.epub", FONTS_EPUB), ("/b.epub", FONTS_EPUB)];
        let mut ui = reading_fonts(&files, "/a.epub");
        // Turned off away from the reader: book A keeps its fonts for now.
        ui.act(Action::SetBookFonts(false));
        ui.open_book("/b.epub");
        rendered(&mut ui);
        let b = ui.reader().unwrap();
        assert_eq!(b.font_bytes(), 0);
        let mut fresh = reading_with(&files);
        fresh.open_book("/b.epub");
        rendered(&mut fresh);
        let lines: Vec<_> = b.line_boxes().collect();
        assert_eq!(lines, fresh.reader().unwrap().line_boxes().collect::<Vec<_>>(), "laid out in the reader's font");
    }

    #[test]
    fn a_failed_open_gives_the_open_book_its_fonts_back() {
        let mut ui = reading_fonts(&[("/a.epub", FONTS_EPUB)], "/a.epub");
        // Nothing lost: a failed open doesn't lay the book out again.
        ui.open_book("/missing.epub");
        assert!(!ui.restyle);
        // A book that loaded its fonts, then failed, took A's.
        ui.engine().set_book(Vec::new());
        ui.open_book("/missing.epub");
        assert!(ui.restyle);
        // Both notices.
        ui.act(Action::Back);
        ui.act(Action::Back);
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::Reader);
        assert!(ui.reader().unwrap().font_bytes() > 0);
    }

    #[test]
    fn a_font_that_fails_to_load_keeps_the_books_fonts() {
        // A family whose regular face is over `FAMILY_BUDGET`: listed, but it
        // won't load.
        let mut big = include_bytes!("reader/testdata/book-sans.ttf").to_vec();
        big.resize(7 << 20, 0);
        let mut ui = reading_fonts(&[("/a.epub", FONTS_EPUB), ("/.kinda/fonts/Big.ttf", &big)], "/a.epub");
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        rendered(&mut ui);
        let i = ui.families.iter().position(|f| f.name == "Inter").unwrap();
        ui.act(Action::PickFont(i as u16));
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::Notice);
        ui.act(Action::Back);
        ui.act(Action::Back);
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::Reader);
        assert!(ui.reader().unwrap().font_bytes() > 0);
    }

    #[test]
    fn margins_step_within_their_ranges_and_are_saved() {
        let mut ui = reading();
        let area = ui.reader().unwrap().area();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(1)));
        rendered(&mut ui);
        // The Left margin row: row 6 of the Layout tab.
        tap(&mut ui, 300, panel_row(5));
        assert_eq!(ui.screen(), Screen::Typography { page: 1, chosen: Some(Stepped::Margin(Side::Left)) });
        rendered(&mut ui);
        for _ in 0..5 {
            ui.act(Action::Step(Stepped::Margin(Side::Left), 4));
        }
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(ui.settings.margins.left, 60);
        for _ in 0..40 {
            ui.act(Action::Step(Stepped::Margin(Side::Top), -4));
        }
        assert_eq!(ui.settings.margins.top, 48, "the status bar keeps its room");
        ui.act(Action::Back); // straight to the page
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).margins, Some([48, 56, 60, 40]));
        rendered(&mut ui);
        let moved = ui.reader().unwrap().area();
        assert_eq!((moved.top_left.x, moved.size.width), (area.top_left.x + 20, area.size.width - 20), "laid out in the new area");
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).settings.margins.left, 60, "restored at the next start");
    }

    #[test]
    fn letter_spacing_steps_by_a_pixel_and_is_saved_alone() {
        let mut ui = reading();
        ui.handle(Event::Key(Key::Next));
        let (before, pages) = (ui.reader().unwrap().position(), ui.reader().unwrap().page_in_chapter().1);
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        rendered(&mut ui);
        tap(&mut ui, 300, panel_row(3)); // under Line spacing
        assert_eq!(ui.screen(), Screen::Typography { page: 0, chosen: Some(Stepped::LetterSpacing) });
        rendered(&mut ui);
        ui.act(Action::Step(Stepped::LetterSpacing, -1));
        assert_eq!((ui.settings.letter_spacing, rendered(&mut ui)), (0, None), "nothing below 0");
        for _ in 0..5 {
            ui.act(Action::Step(Stepped::LetterSpacing, 1));
        }
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial), "black and white, like the size");
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).letter_spacing, None, "not saved while stepping");
        ui.act(Action::Back); // straight to the page
        ui.persist();
        let saved = progress::load_state(&mut ui.storage);
        assert_eq!(saved, progress::State { recent: saved.recent.clone(), letter_spacing: Some(5), ..Default::default() }, "no other setting is written");
        rendered(&mut ui);
        let (reader, next) = (ui.reader().unwrap(), ui.reader().unwrap().page_in_chapter().1);
        assert!(next > pages, "laid out with the letters apart");
        assert!(reader.position().offset <= before.offset, "the page still holds the old page's first letter");
        for _ in 0..20 {
            ui.act(Action::Step(Stepped::LetterSpacing, 1));
        }
        assert_eq!(ui.settings.letter_spacing, 6);
        let storage = core::mem::take(&mut ui.storage);
        let mut ui = Ui::new(storage);
        assert_eq!(ui.settings.letter_spacing, 5, "restored at the next start");
        // Back at 0 it's the default again: nothing is pinned.
        ui.act(Action::Step(Stepped::LetterSpacing, -5));
        ui.flush();
        assert_eq!(progress::load_state(&mut ui.storage).letter_spacing, None);
    }

    #[test]
    fn an_odd_saved_letter_spacing_is_clamped_or_unset() {
        let load = |letter_spacing: &str| {
            let json = alloc::format!(r#"{{"recent":["/a.txt"],"size":40{letter_spacing}}}"#);
            let ui = Ui::new(MemStorage::with(&[("/.kinda/state.json", json.as_bytes())]));
            assert_eq!(ui.settings.size, 40, "the rest of the state stays: {letter_spacing}");
            ui.settings.letter_spacing
        };
        assert_eq!(load(""), 0, "a file from before the setting");
        assert_eq!((load(r#","letter_spacing":4"#), load(r#","letter_spacing":200"#)), (4, 6));
        for garbage in ["-1", "300", "1.5", r#""2""#, "[]", "{}", "null", "true"] {
            assert_eq!(load(&alloc::format!(r#","letter_spacing":{garbage}"#)), 0, "{garbage}");
        }
    }

    #[test]
    fn paragraph_spacing_steps_by_quarter_lines_and_is_saved() {
        let mut ui = reading();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(1)));
        rendered(&mut ui);
        // The second row of the Layout tab, under Alignment.
        tap(&mut ui, 300, panel_row(1));
        assert_eq!(ui.screen(), Screen::Typography { page: 1, chosen: Some(Stepped::ParagraphSpacing) });
        rendered(&mut ui);
        ui.act(Action::Step(Stepped::ParagraphSpacing, 4));
        ui.act(Action::Step(Stepped::ParagraphSpacing, 4));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(ui.settings.paragraph_space, 8, "half a line");
        for _ in 0..10 {
            ui.act(Action::Step(Stepped::ParagraphSpacing, -4));
        }
        assert_eq!(ui.settings.paragraph_space, 0);
        for _ in 0..10 {
            ui.act(Action::Step(Stepped::ParagraphSpacing, 4));
        }
        assert_eq!(ui.settings.paragraph_space, 24, "at most 1.5 lines");
        ui.act(Action::Back);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).paragraph_space, Some(24));
        assert!(ui.restyle);
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).settings.paragraph_space, 24, "restored at the next start");
    }

    #[test]
    fn indent_steps_by_a_fifth_of_an_em_and_is_saved() {
        let mut ui = reading();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(1)));
        rendered(&mut ui);
        // The third row of the Layout tab.
        tap(&mut ui, 300, panel_row(2));
        assert_eq!(ui.screen(), Screen::Typography { page: 1, chosen: Some(Stepped::Indent) });
        rendered(&mut ui);
        ui.act(Action::Step(Stepped::Indent, 2));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(layout::tenths(ui.settings.indent), 16, "1.4 em to 1.6");
        for _ in 0..20 {
            ui.act(Action::Step(Stepped::Indent, -2));
        }
        assert_eq!(ui.settings.indent, 0);
        for _ in 0..20 {
            ui.act(Action::Step(Stepped::Indent, 2));
        }
        assert_eq!(layout::tenths(ui.settings.indent), 30, "at most 3 em");
        ui.act(Action::Back);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).indent, Some(48));
        assert!(ui.restyle);
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).settings.indent, 48, "restored at the next start");
    }

    #[test]
    fn panel_rows_and_cells_choose_and_set_what_they_show() {
        let style = |chosen| Screen::Typography { page: 0, chosen: Some(chosen) };
        let mut ui = Ui::new(MemStorage::default());
        ui.act(Action::Open(Screen::typography(0)));
        // The last three rows: Text weight, Anti-aliasing, Text darkness.
        rendered(&mut ui);
        tap(&mut ui, 200, panel_row(6));
        assert_eq!(ui.screen(), style(Stepped::Darkness));
        rendered(&mut ui);
        tap(&mut ui, 200, panel_row(5));
        assert!(!ui.render.antialias, "the toggle's whole row takes the tap");
        // Off: the darkness row is gone with its - and +, and a tap where it
        // was does nothing.
        let none = Screen::Typography { page: 0, chosen: None };
        assert_eq!(ui.screen(), none);
        rendered(&mut ui);
        for x in [200, MINUS_X, PLUS_X] {
            tap(&mut ui, x, panel_row(6));
            assert_eq!((ui.screen(), ui.render.darkness), (none, Render::default().darkness));
        }
        // Back on, with a second tap queued before the redraw, where the
        // darkness row is about to appear: the panel hasn't shown that row,
        // so the tap is dropped. After the redraw the row takes taps.
        tap(&mut ui, 200, panel_row(5));
        assert!(ui.render.antialias);
        tap(&mut ui, 200, panel_row(6));
        assert_eq!(ui.screen(), none, "a tap on a row not yet drawn");
        rendered(&mut ui);
        tap(&mut ui, 200, panel_row(6));
        assert_eq!(ui.screen(), style(Stepped::Darkness));
        rendered(&mut ui);
        tap(&mut ui, 200, panel_row(4));
        assert_eq!(ui.screen(), style(Stepped::Weight));
        rendered(&mut ui);
        tap(&mut ui, PLUS_X, panel_row(4));
        assert_eq!(ui.render.weight16, 4);
        ui.act(Action::Open(Screen::typography(1)));
        // Alignment leads the Layout tab: its Left button, then the rows.
        rendered(&mut ui);
        tap(&mut ui, 466, panel_row(0));
        assert!(!ui.settings.justify);
        for (i, side) in [(4, Side::Bottom), (6, Side::Right)] {
            rendered(&mut ui);
            tap(&mut ui, 200, panel_row(i));
            assert_eq!(ui.screen(), Screen::Typography { page: 1, chosen: Some(Stepped::Margin(side)) });
        }
        ui.act(Action::Open(Screen::typography(2)));
        for (x, hinting) in [(466, Hinting::Light), (342, Hinting::Off), (590, Hinting::Full)] {
            rendered(&mut ui);
            tap(&mut ui, x, panel_row(4));
            assert_eq!(ui.render.hinting, hinting);
        }
    }

    /// The - and the + of a chosen row: 88 px wide each, around 120 px of
    /// value, the + 8 px from the safe area's edge.
    const PLUS_X: i32 = 682 - 8 - 44;
    const MINUS_X: i32 = PLUS_X - 88 - 120;

    /// The middle of row `i` on a Typography tab, under the preview.
    const fn panel_row(i: i32) -> i32 {
        2 + 48 + 96 + 252 + i * 96 + 48
    }

    /// The middle of tab `i` of `n`, at the bottom.
    const fn tab_point(i: i32, n: i32) -> Point {
        Point::new(34 + (2 * i + 1) * 616 / (2 * n), 1214 - 48)
    }

    #[test]
    fn tabs_and_page_keys_show_the_same_pages() {
        type AtTab = fn(u8) -> Screen;
        let kinds: [(AtTab, i32); 3] = [(Screen::typography, 3), (|page| Screen::StatusBar { page }, 2), (|page| Screen::Controls { page }, 2)];
        for (screen, count) in kinds {
            let mut ui = new();
            ui.act(Action::Open(screen(0)));
            assert_eq!(i32::from(screen(0).pages()), count);
            rendered(&mut ui);
            for i in (0..count).rev() {
                ui.handle(Event::Tap(tab_point(i, count)));
                assert_eq!(ui.screen(), screen(i as u8));
                assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
                // The tab shown already changes nothing.
                ui.handle(Event::Tap(tab_point(i, count)));
                assert_eq!(rendered(&mut ui), None);
            }
            for (forward, back) in [(Key::Next, Key::Prev), (Key::VolumeDown, Key::VolumeUp)] {
                for i in (1..count).chain([count - 1]) {
                    ui.handle(Event::Key(forward));
                    assert_eq!(ui.screen(), screen(i as u8), "stops at the last");
                }
                for i in (0..count - 1).rev().chain([0]) {
                    ui.handle(Event::Key(back));
                    assert_eq!(ui.screen(), screen(i as u8), "and at the first");
                }
            }
        }
    }

    /// A tab must never scroll or page (design rule 8c): on every tab of the
    /// three screens nothing is drawn, and nothing takes a tap, between its
    /// last row and the tabs, and the rows end above them.
    #[test]
    fn every_tab_ends_above_the_tabs() {
        const TABS_TOP: i32 = 1214 - 96;
        let two = Controls { layout: Layout::Two, ..Controls::default() };
        let full = [Slot::ButtonHold(Button::Prev), Slot::ButtonHold(Button::Next), Slot::PowerPress].into_iter().fold(Controls::default(), |c, slot| c.with(slot, Command::PrevChapter));
        let screens = (0..3).map(Screen::typography).chain((0..2).map(|page| Screen::StatusBar { page })).chain((0..2).map(|page| Screen::Controls { page }));
        for screen in screens {
            for controls in [Controls::default(), two, full] {
                let mut ui = new();
                ui.device.controls = controls;
                ui.act(Action::Open(screen));
                // What's left after a layout pass: 0 if the rows reach the
                // tabs, or go past them.
                let mut target = NullTarget;
                let mut frame = Frame::draw(&mut target);
                screens::build(screen, &ui.ctx(), &mut frame);
                let rest = frame.rest();
                assert!(rest.size.height > 0, "{screen:?}: the rows reach the tabs");
                // The tabs' light line is the first thing drawn from their top on.
                let mut touched = Touched::default();
                screens::build(screen, &ui.ctx(), &mut Frame::over(&mut touched));
                assert!(touched.0.contains(TABS_TOP), "{screen:?}: the tabs' line");
                assert!(!touched.0.contains(TABS_TOP - 1), "{screen:?}: nothing right above the tabs");
                for x in (0..684).step_by(6) {
                    let hit = |y| {
                        let mut frame = Frame::hit_test(Point::new(x, y));
                        screens::build(screen, &ui.ctx(), &mut frame);
                        frame.hit()
                    };
                    assert_eq!(hit(TABS_TOP - 1), None, "{screen:?} at {x}");
                    // Inside the margins every column of the tabs takes taps,
                    // from their top row to their bottom one.
                    let tab = matches!((hit(TABS_TOP), hit(1213)), (Some(Action::Tab(a)), Some(Action::Tab(b))) if a == b);
                    assert_eq!(tab, (34..650).contains(&x), "{screen:?} at {x}");
                }
            }
        }
    }

    /// Typography opened from the reader menu, drawn, with a finger held on
    /// the + of `which` (its row `row` on tab `page`).
    fn holding_plus(page: u8, row: i32, which: Stepped) -> Ui {
        let mut ui = reading();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::typography(page)));
        rendered(&mut ui);
        ui.act(Action::Choose(which));
        rendered(&mut ui);
        ui.tick(1000);
        ui.handle(Event::LongPress(Point::new(PLUS_X, panel_row(row))));
        ui
    }

    /// `tick`, and `work` if the deadline passed, as the firmware's loop does.
    fn wake(ui: &mut Ui, ms: u64) -> bool {
        ui.tick(ms);
        ui.deadline().is_some_and(|d| d <= ms) && ui.work()
    }

    #[test]
    fn holding_plus_steps_until_the_finger_lifts() {
        let mut ui = holding_plus(0, 1, Stepped::Size);
        assert_eq!(ui.settings.size, 33, "the hold itself steps once");
        // Not before the panel showed that step, however late it is.
        assert!(!wake(&mut ui, 5000));
        assert_eq!(ui.settings.size, 33);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert!(wake(&mut ui, 5000), "then at once: its time has passed");
        assert_eq!(ui.settings.size, 34, "one step for the wait, not several");
        rendered(&mut ui);
        assert_eq!(ui.deadline(), Some(5000 + REPEAT_MS));
        assert!(!wake(&mut ui, 5000 + REPEAT_MS - 1));
        assert!(wake(&mut ui, 5000 + REPEAT_MS));
        assert_eq!(ui.settings.size, 35);
        rendered(&mut ui);
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).size, None, "not saved while stepping");
        ui.handle(Event::LongPressEnd);
        assert_eq!((ui.repeat_at(), rendered(&mut ui)), (None, None));
        assert!(!wake(&mut ui, 9000));
        assert_eq!(ui.settings.size, 35);
    }

    #[test]
    fn a_step_that_never_showed_is_the_last() {
        let mut ui = holding_plus(0, 1, Stepped::Size);
        rendered(&mut ui);
        ui.stop_repeat();
        // Nor does it go on once the panel works again and the finger, which
        // the firmware then ignores, is still down.
        assert!(!wake(&mut ui, 9000));
        assert_eq!((ui.settings.size, ui.repeat_at()), (33, None));
    }

    #[test]
    fn holding_plus_stops_at_the_limit() {
        // Text weight goes to +2 px in steps of a quarter, on a gray update.
        let mut ui = holding_plus(0, 4, Stepped::Weight);
        let mut ms = 1000;
        while rendered(&mut ui).is_some() {
            ms += REPEAT_MS;
            assert!(wake(&mut ui, ms));
            assert!(ms < 20_000, "it ends");
        }
        assert_eq!(ui.render.weight16, 32);
        assert_eq!((ui.repeat_at(), wake(&mut ui, ms + 5000)), (None, false));
    }

    #[test]
    fn anything_else_ends_a_held_step() {
        type Input = fn(&mut Ui);
        let inputs: [(&str, Input); 6] = [
            ("a tap on another row", |ui| tap(ui, 200, panel_row(2))),
            ("a page key", |ui| ui.handle(Event::Key(Key::Next))),
            ("HOME", |ui| ui.handle(Event::Key(Key::Home))),
            ("the low battery dialog", |ui| {
                ui.set_battery(battery(5, false));
            }),
            ("the pull-down", |ui| ui.handle(Event::PullDown)),
            ("the lock screen", |ui| ui.lock()),
        ];
        for (what, input) in inputs {
            let mut ui = holding_plus(0, 1, Stepped::Size);
            rendered(&mut ui);
            input(&mut ui);
            rendered(&mut ui);
            assert_eq!(ui.repeat_at(), None, "{what}");
            wake(&mut ui, 3000);
            assert_eq!(ui.settings.size, 33, "{what}");
        }
        // The finger lifting after that is no input of its own: it doesn't
        // close the dialog or wake the lock screen.
        let mut ui = holding_plus(0, 1, Stepped::Size);
        ui.set_battery(battery(5, false));
        ui.handle(Event::LongPressEnd);
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(5)));
        ui.lock();
        ui.handle(Event::LongPressEnd);
        assert_eq!(ui.screen(), Screen::Lock);
    }

    /// Rule 1.7: a hold that began where another row had its + chooses
    /// nothing and steps nothing.
    #[test]
    fn a_hold_steps_only_the_row_that_shows_plus() {
        let mut ui = reading();
        ui.act(Action::Open(Screen::typography(0)));
        let before = ui.screen();
        rendered(&mut ui);
        tap(&mut ui, 200, panel_row(2)); // Line spacing
        assert_ne!(ui.screen(), before, "the firmware drops taps queued before this shows");
        rendered(&mut ui);
        let (settings, shown) = (ui.settings, ui.screen());
        for x in [200, MINUS_X, PLUS_X] {
            ui.handle(Event::LongPress(Point::new(x, panel_row(1))));
            assert_eq!((ui.settings, ui.screen(), ui.repeat_at()), (settings, shown, None), "Size's row at {x}");
        }
        ui.handle(Event::LongPress(Point::new(MINUS_X, panel_row(2))));
        assert_eq!((ui.settings.line_height, ui.settings.size), (140, 32));
        // Text darkness before it shows takes no hold either.
        ui.handle(Event::LongPressEnd);
        ui.act(Action::SetAntiAlias(false));
        rendered(&mut ui);
        ui.act(Action::SetAntiAlias(true));
        ui.act(Action::Choose(Stepped::Darkness));
        ui.handle(Event::LongPress(Point::new(PLUS_X, panel_row(6))));
        assert_eq!(ui.render.darkness, Render::default().darkness);
    }

    /// The black and the gray pixels in the preview box's middle.
    fn preview_pixels(ui: &Ui) -> (usize, usize) {
        let frame = full_frame(ui);
        let width = SCREEN_SIZE.width as usize;
        // Inside the box's outline: x 60 to 620, y 180 to 370.
        let rows = frame.0.chunks(width).skip(180).take(190).flat_map(|row| &row[60..620]);
        rows.fold((0, 0), |(black, gray), &color| match color {
            0 => (black + 1, gray),
            15 => (black, gray),
            _ => (black, gray + 1),
        })
    }

    #[test]
    fn steps_draw_the_preview_fast_or_gray() {
        let mut ui = reading();
        ui.act(Action::Open(Screen::typography(0)));
        rendered(&mut ui);
        let grays = |ui: &Ui| {
            let (black, gray) = preview_pixels(ui);
            assert!(black > 0);
            gray > 0
        };
        assert!(grays(&ui), "it opens looking like the page");
        ui.act(Action::Step(Stepped::Size, 1));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert!(!grays(&ui), "black and white for the fast update");
        // Another row that moves text: only the rows change.
        ui.act(Action::Choose(Stepped::LineSpacing));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert!(!grays(&ui));
        // Weight and darkness need the grays, from before the first step.
        ui.act(Action::Choose(Stepped::Weight));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert!(grays(&ui));
        for (which, by) in [(Stepped::Weight, 4), (Stepped::Darkness, 10)] {
            ui.act(Action::Choose(which));
            rendered(&mut ui);
            ui.act(Action::Step(which, by));
            assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
            assert!(grays(&ui), "{which:?}");
        }
        // A toggle after a step shows as the page will look.
        ui.act(Action::Step(Stepped::Size, 1));
        rendered(&mut ui);
        ui.act(Action::SetHyphenation(false));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert!(grays(&ui));
    }

    #[test]
    fn back_from_typography_goes_where_it_came_from() {
        let mut ui = reading();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::typography(0)));
        // Through the font list and back: still from the menu.
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        ui.act(Action::Back);
        assert_eq!(ui.screen(), Screen::typography(0));
        ui.act(Action::Tab(1));
        rendered(&mut ui);
        tap(&mut ui, 40, 90);
        assert_eq!(ui.stack, [Screen::Home, Screen::Reader]);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        // The menu's other screens still go back to it.
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::RuledLines));
        ui.act(Action::Back);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        let mut ui = new();
        for screen in [Screen::Settings, Screen::ReaderDefaults, Screen::typography(0)] {
            ui.act(Action::Open(screen));
        }
        ui.act(Action::Back);
        assert_eq!(ui.screen(), Screen::ReaderDefaults);
    }

    #[test]
    fn sleeping_on_typography_saves_its_values() {
        let mut ui = Ui::new(MemStorage::default());
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Choose(Stepped::LineSpacing));
        ui.act(Action::Step(Stepped::LineSpacing, 10));
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).line_height, None);
        ui.sleep();
        assert_eq!(progress::load_state(&mut ui.storage).line_height, Some(160));
    }

    #[test]
    fn ruled_lines_are_set_from_their_screen_and_saved() {
        use crate::ruled::{Darkness, LIGHT, Style};
        let mut ui = new();
        ui.act(Action::Open(Screen::RuledLines));
        rendered(&mut ui);
        // Rows of 96 px under the strip, the header and the preview.
        let row = |row: i32| 2 + 48 + 96 + 274 + row * 96 + 48;
        assert!(!ui.ruled.on, "off by default");
        // The toggle's label; Dotted, 3 px and Light are the last options;
        // then Fill to bottom, which starts on.
        for (x, r) in [(100, 0), (600, 1), (600, 2), (600, 3), (100, 4)] {
            tap(&mut ui, x, row(r));
            assert_eq!(rendered(&mut ui), Some(Refresh::Screen), "row {r}");
        }
        let set = ruled::Settings { on: true, style: Style::Dotted, thickness: 3, darkness: Darkness::Gray(LIGHT), to_bottom: false };
        assert_eq!(ui.ruled, set);
        // The option already chosen changes nothing.
        tap(&mut ui, 600, row(1));
        assert_eq!(rendered(&mut ui), None);
        ui.persist();
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).ruled, set, "restored at the next start");
    }

    #[test]
    fn odd_saved_ruled_lines_are_clamped_or_unset() {
        use crate::ruled::{DARK, Darkness};
        let load = |ruled: &str| {
            let json = alloc::format!(r#"{{"recent":["/a.txt"],"size":40,"ruled":{ruled}}}"#);
            let ui = Ui::new(MemStorage::with(&[("/.kinda/state.json", json.as_bytes())]));
            assert_eq!(ui.settings.size, 40, "the rest of the state stays: {ruled}");
            ui.ruled
        };
        let d = ruled::Settings::default();
        assert_eq!(load(r#"{"on":true}"#), ruled::Settings { on: true, ..d }, "missing fields are the defaults");
        assert_eq!(load(r#"{"on":true,"thickness":200,"darkness":{"Gray":3}}"#), ruled::Settings { on: true, thickness: 3, darkness: Darkness::Gray(DARK), ..d });
        for garbage in [r#"{"on":true,"thickness":300}"#, r#"{"on":true,"style":"Wavy"}"#, r#"{"on":true,"darkness":{"Gray":-1}}"#, "[]", "7", "null"] {
            assert_eq!(load(garbage), d, "{garbage}");
        }
    }

    #[test]
    fn defaults_are_not_pinned_and_odd_values_snap() {
        let mut state = progress::State::default();
        save_settings(&mut state, &Settings::default(), Render::default(), ruled::Settings::default());
        assert_eq!(state, progress::State::default(), "nothing at its default is written");
        let mut wider = Settings::default();
        wider.margins.left = 60;
        save_settings(&mut state, &wider, Render::default(), ruled::Settings::default());
        assert_eq!((state.margins, state.size), (Some([52, 56, 60, 40]), None));
        // A hand edit off the steppers' grid snaps back onto it.
        let odd = progress::State { line_height: Some(155), indent: Some(23), ..Default::default() };
        let s = restored(&odd);
        assert_eq!((s.line_height, layout::tenths(s.indent)), (160, 14));
    }

    #[test]
    fn darkness_weight_and_hinting_apply_and_are_saved() {
        let mut ui = reading();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Choose(Stepped::Darkness));
        rendered(&mut ui);
        ui.act(Action::Step(Stepped::Darkness, 10));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen), "grays change: a gray update");
        assert_eq!(ui.engine().render().darkness, 10, "the engine draws with it at once");
        // Both ends stop, and a step past one redraws nothing.
        for _ in 0..20 {
            ui.act(Action::Step(Stepped::Darkness, 10));
        }
        assert_eq!(ui.render.darkness, 100);
        rendered(&mut ui);
        ui.act(Action::Step(Stepped::Darkness, 10));
        assert_eq!((ui.render.darkness, rendered(&mut ui)), (100, None));
        for _ in 0..20 {
            ui.act(Action::Step(Stepped::Darkness, -10));
        }
        assert_eq!(ui.render.darkness, 0);
        rendered(&mut ui);
        ui.act(Action::Step(Stepped::Darkness, -10));
        assert_eq!((ui.render.darkness, rendered(&mut ui)), (0, None));
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).render, None, "not saved while stepping");
        ui.act(Action::Tab(2));
        ui.persist();
        assert_eq!(progress::load_state(&mut ui.storage).render, None, "nor on another tab");
        // The hinting group's first cell (Off) and +weight steps.
        ui.act(Action::SetHinting(Hinting::Off));
        ui.act(Action::Step(Stepped::Weight, 4));
        ui.act(Action::Back);
        ui.persist();
        let saved = progress::load_state(&mut ui.storage).render.unwrap();
        assert_eq!(saved, Render { antialias: true, darkness: 0, weight16: 4, hinting: Hinting::Off });
        let storage = core::mem::take(&mut ui.storage);
        let mut ui = Ui::new(storage);
        assert_eq!(ui.engine().render(), saved, "restored at the next start");
    }

    #[test]
    fn anti_aliasing_toggles_and_keeps_the_darkness() {
        let mut ui = reading();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Choose(Stepped::Darkness));
        ui.act(Action::Step(Stepped::Darkness, 70));
        rendered(&mut ui);
        // Off: the engine follows at once, and the screen takes a gray
        // update, since it was drawn with gray edges.
        ui.act(Action::SetAntiAlias(false));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(ui.engine().render(), Render { antialias: false, darkness: 70, ..Render::default() });
        // The same value again changes and redraws nothing.
        ui.act(Action::SetAntiAlias(false));
        assert_eq!(rendered(&mut ui), None);
        // It can't be chosen while off: the row isn't there.
        ui.act(Action::Choose(Stepped::Darkness));
        assert_eq!(ui.screen(), Screen::Typography { page: 0, chosen: None });
        // Saved off with its darkness, and restored so.
        ui.act(Action::Back);
        ui.persist();
        let saved = progress::load_state(&mut ui.storage).render.unwrap();
        assert_eq!(saved, Render { antialias: false, darkness: 70, ..Render::default() });
        let storage = core::mem::take(&mut ui.storage);
        let mut ui = Ui::new(storage);
        assert_eq!(ui.engine().render(), saved);
        // Back on: a gray update again, at the darkness from before.
        ui.act(Action::Open(Screen::typography(0)));
        rendered(&mut ui);
        ui.act(Action::SetAntiAlias(true));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(ui.engine().render(), Render { darkness: 70, ..Render::default() });
        ui.act(Action::Choose(Stepped::Darkness));
        assert_eq!(ui.screen(), Screen::Typography { page: 0, chosen: Some(Stepped::Darkness) });
    }

    #[test]
    fn saved_render_values_are_clamped_at_start() {
        // A hand-edited file: the nearest step from 0 to 100, on or off.
        let files = [(&br#"{"render":{"darkness":250,"weight16":4}}"#[..], true, 100), (br#"{"render":{"darkness":37}}"#, true, 40), (br#"{"render":{"antialias":false,"darkness":104}}"#, false, 100)];
        for (state, antialias, darkness) in files {
            let mut ui = Ui::new(MemStorage::with(&[("/.kinda/state.json", state)]));
            assert_eq!((ui.render.antialias, ui.render.darkness), (antialias, darkness));
            assert_eq!(ui.engine().render(), ui.render);
        }
        // A block this firmware can't read (the one-stepper form this
        // setting had for a day) is the default.
        let mut ui = Ui::new(MemStorage::with(&[("/.kinda/state.json", br#"{"render":{"antialias":{"On":20}}}"#)]));
        assert_eq!(ui.engine().render(), Render::default());
    }

    #[test]
    fn the_font_list_checks_the_current_family_and_picks_another() {
        let inter: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
        let mut ui = Ui::new(MemStorage::with(&[("/.kinda/fonts/I.ttf", inter), ("/.kinda/fonts/bad.ttf", b"nope")]));
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        let names: Vec<&str> = ui.families.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, [fonts::BUILTIN, "Inter"]);
        assert!(rendered(&mut ui).is_some());
        // Rows start below the strip and header; the second row is Inter.
        tap(&mut ui, 300, 2 + 48 + 96 + 120 + 60);
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::typography(0));
        assert_eq!(ui.engine().family(), "Inter");
        let state = progress::load_state(&mut ui.storage);
        assert_eq!(state.font.as_deref(), Some("Inter"));
        assert_eq!(state.font_files[0].as_deref(), Some("/.kinda/fonts/I.ttf"));
        // A family that fails to load: a notice, and the old family stays.
        let broken = fonts::Family { name: String::from("Broken"), faces: [Some(fonts::Source::Card(String::from("/.kinda/fonts/bad.ttf"))), None, None, None] };
        ui.pick_font(&broken);
        assert_eq!(ui.screen(), Screen::Notice);
        assert_eq!(ui.notice_title, s::CANT_LOAD_FONT);
        assert_eq!(ui.engine().family(), "Inter");
    }

    pub(super) const INTER: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");

    #[test]
    fn picking_a_font_while_reading_lays_the_book_out_with_it() {
        let mut ui = reading_with(&[("/.kinda/fonts/I.ttf", INTER), ("/.kinda/fonts/bad.ttf", b"nope")]);
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        // A broken family: a notice, and the book keeps its fonts and pages.
        let broken = fonts::Family { name: String::from("Broken"), faces: [Some(fonts::Source::Card(String::from("/.kinda/fonts/bad.ttf"))), None, None, None] };
        ui.pick_font(&broken);
        assert_eq!(ui.screen(), Screen::Notice);
        assert!(!ui.restyle, "same fonts: no new layout");
        assert_eq!(ui.reader().unwrap().family(), fonts::BUILTIN);
        ui.act(Action::Back);
        let inter = ui.families.iter().position(|f| f.name == "Inter").unwrap();
        ui.act(Action::PickFont(inter as u16));
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::typography(0));
        ui.act(Action::Back); // straight to the page
        assert!(rendered(&mut ui).is_some());
        assert_eq!(ui.reader().unwrap().family(), "Inter");
        assert!(!ui.restyle);
    }

    #[test]
    fn home_from_typography_saves_the_size() {
        let mut ui = new();
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Step(Stepped::Size, -1));
        ui.handle(Event::Key(Key::Home));
        assert_eq!(progress::load_state(&mut ui.storage).size, Some(31));
    }

    #[test]
    fn the_font_list_pages_and_picks_on_page_two() {
        // Ten one-face families named F0 to F9, plus the built-in one.
        let mut ui = new();
        for i in 0..10u8 {
            let mut font = INTER.to_vec();
            rename(&mut font, i);
            ui.storage.files.insert(alloc::format!("/.kinda/fonts/f{i}.ttf"), font);
        }
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        assert_eq!(ui.families.len(), 11);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Fonts { page: 1 });
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Fonts { page: 1 }, "no page past the last");
        rendered(&mut ui);
        // Page 2's rows start under the pager; its first is the ninth family.
        let hit = |y| {
            let mut frame = Frame::hit_test(Point::new(300, y));
            screens::build(ui.screen(), &ui.ctx(), &mut frame);
            frame.hit()
        };
        let at = (0..1216).step_by(8).find_map(|y| match hit(y) {
            Some(Action::PickFont(i)) => Some(i),
            _ => None,
        });
        assert_eq!(at, Some(FONT_ROWS as u16));
        let name = ui.families[FONT_ROWS].name.clone();
        ui.act(Action::PickFont(FONT_ROWS as u16));
        rendered(&mut ui);
        assert_eq!(ui.engine().family(), name);
    }

    /// Changes Inter's family name to "Fnter" with `i` for the 'n', so each
    /// copy lists as its own family.
    fn rename(font: &mut [u8], i: u8) {
        // UTF-16BE "Inter" in the name table.
        let from = [0, b'I', 0, b'n', 0, b't', 0, b'e', 0, b'r'];
        let mut at = 0;
        while let Some(p) = font[at..].windows(from.len()).position(|w| w == from) {
            font[at + p + 1] = b'F';
            font[at + p + 3] = b'0' + i;
            at += p + from.len();
        }
    }

    #[test]
    fn the_page_center_opens_the_menu_with_a_fast_update() {
        let mut ui = reading();
        tap(&mut ui, 342, 600);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        tap(&mut ui, 342, 50); // the top bar does nothing
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        tap(&mut ui, 342, 600); // the page closes it
        assert_eq!(ui.screen(), Screen::Reader);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        // Page keys over the menu close it and turn.
        tap(&mut ui, 342, 600);
        ui.handle(Event::Key(Key::Next));
        assert_eq!((ui.screen(), ui.reader().unwrap().page_in_chapter().0), (Screen::Reader, 1));
    }

    #[test]
    fn go_to_opens_on_chapter_with_chapter_first() {
        let mut ui = reading();
        ui.reader.as_mut().unwrap().go_to(&mut ui.storage, Position { chapter: 4, offset: 0 }).unwrap();
        tap(&mut ui, 342, 600);
        tap(&mut ui, 342, 1160); // Go to, the middle tool
        assert_eq!(ui.screen(), Screen::GoTo { mode: GoMode::Chapter, value: 4 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        // +10 stops at the last chapter, -1 steps back, keys step too.
        ui.act(Action::GoStep(10));
        assert_eq!(ui.screen(), Screen::GoTo { mode: GoMode::Chapter, value: 11 });
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(ui.screen(), Screen::GoTo { mode: GoMode::Chapter, value: 10 });
        ui.act(Action::GoConfirm);
        assert_eq!(ui.screen(), Screen::Reader);
        assert_eq!(ui.reader().unwrap().chapter_title(), Some("Chapter 11"));
    }

    #[test]
    fn go_to_tabs_and_percent() {
        let mut ui = reading();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        ui.act(Action::GoMode(GoMode::Percent));
        assert!(matches!(ui.screen(), Screen::GoTo { mode: GoMode::Percent, .. }));
        ui.act(Action::GoStep(50));
        ui.act(Action::GoConfirm);
        let p = ui.reader().unwrap().progress();
        assert!((0.45..0.6).contains(&p), "{p}");
        // Cancel goes back to the menu with a fast update.
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        rendered(&mut ui);
        ui.act(Action::Back);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
    }

    #[test]
    fn go_to_tab_order_on_screen() {
        let mut ui = reading();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        // Find the tabs by tapping across the dialog's tab row.
        let mut seen = alloc::vec::Vec::new();
        for y in (300..1016).step_by(10) {
            for x in [150, 530] {
                let mut frame = Frame::hit_test(Point::new(x, y));
                screens::build(ui.screen(), &ui.ctx(), &mut frame);
                if let Some(Action::GoMode(m)) = frame.hit()
                    && !seen.contains(&(x, m))
                {
                    seen.push((x, m));
                }
            }
        }
        assert!(seen.contains(&(150, GoMode::Chapter)) && seen.contains(&(530, GoMode::Percent)), "{seen:?}");
    }

    #[test]
    fn contents_open_at_the_current_entry_and_jump() {
        let mut ui = reading();
        ui.reader.as_mut().unwrap().go_to(&mut ui.storage, Position { chapter: 11, offset: 0 }).unwrap();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::Toc { page: 0 }));
        assert_eq!(ui.screen(), Screen::Toc { page: 1 }, "chapter 12 is on the second page of 10");
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(ui.screen(), Screen::Toc { page: 0 });
        ui.act(Action::TocEntry(2));
        assert_eq!(ui.screen(), Screen::Reader);
        assert_eq!(ui.reader().unwrap().chapter_title(), Some("Chapter 3"));
        // Back on the menu leaves the book.
        ui.act(Action::Menu(true));
        ui.act(Action::CloseBook);
        assert_eq!(ui.screen(), Screen::Home);
    }

    #[test]
    fn tools_under_go_to_dont_stack_and_the_reader_stays() {
        let mut ui = reading();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        for _ in 0..10 {
            for x in [70, 205, 342, 480, 615] {
                tap(&mut ui, x, 1160);
            }
            ui.act(Action::Menu(true));
            ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        }
        assert!(ui.stack.contains(&Screen::Reader), "{:?}", ui.stack);
        assert!(ui.stack.len() <= MAX_DEPTH);
        ui.act(Action::GoStep(3));
        ui.act(Action::GoConfirm);
        assert_eq!(ui.screen(), Screen::Reader);
    }

    #[test]
    fn go_with_the_starting_value_keeps_the_page() {
        let mut ui = reading();
        for _ in 0..3 {
            ui.handle(Event::Key(Key::Next));
        }
        let page = ui.reader().unwrap().page_in_chapter().0;
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        ui.act(Action::GoConfirm);
        assert_eq!((ui.screen(), ui.reader().unwrap().page_in_chapter().0), (Screen::Reader, page));
    }

    #[test]
    fn opening_a_book_from_the_menu_replaces_the_reader() {
        let mut ui = reading();
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        ui.act(Action::OpenBook(0));
        rendered(&mut ui);
        assert_eq!(ui.stack, [Screen::Home, Screen::Reader]);
        ui.act(Action::Menu(true));
        ui.act(Action::CloseBook);
        assert_eq!(ui.screen(), Screen::Home);
    }

    #[test]
    fn the_deepest_path_fits_the_stack_with_the_lock_screen_over_it() {
        let slot = statusbar::SlotId { edge: statusbar::Edge::Top, place: statusbar::Place::Left };
        let mut ui = reading();
        ui.home();
        ui.act(Action::Open(Screen::Library { page: 0 }));
        ui.act(Action::Details(0));
        ui.act(Action::OpenBook(0));
        rendered(&mut ui);
        ui.act(Action::Menu(true));
        let settings = [Screen::StatusBar { page: 0 }, Screen::StatusSlot(slot), Screen::StatusItem { slot, index: 0 }, Screen::StatusWidth { slot, index: 0 }];
        for screen in settings {
            ui.act(Action::Open(screen));
        }
        let mut path = alloc::vec![Screen::Home, Screen::Library { page: 0 }, Screen::Book { book: 0 }, Screen::Reader, Screen::ReaderMenu];
        path.extend(settings);
        assert_eq!(ui.stack, path);
        // The power stayed on: the next input goes back to where it was.
        ui.lock();
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.stack, path);
    }

    #[test]
    fn the_stack_stays_bounded_and_keeps_home() {
        let mut ui = new();
        for _ in 0..20 {
            ui.act(Action::Open(Screen::Settings));
        }
        assert_eq!(ui.stack.len(), MAX_DEPTH);
        assert_eq!(ui.stack[0], Screen::Home);
    }

    #[test]
    fn every_screen_draws_and_hit_tests() {
        const TOP_LEFT: statusbar::SlotId = statusbar::SlotId { edge: statusbar::Edge::Top, place: statusbar::Place::Left };
        let screens = [
            Screen::Home,
            Screen::Files,
            Screen::Settings,
            Screen::ReaderDefaults,
            Screen::StatusBar { page: 0 },
            Screen::DateTime,
            Screen::StatusBar { page: 1 },
            Screen::StatusSlot(TOP_LEFT),
            Screen::StatusItem { slot: TOP_LEFT, index: 0 },
            Screen::StatusItem { slot: TOP_LEFT, index: 9 },
            Screen::StatusWidth { slot: TOP_LEFT, index: 0 },
            Screen::StatusAdd { slot: TOP_LEFT, page: 1 },
            Screen::Reader,
            Screen::ReaderMenu,
            Screen::GoTo { mode: GoMode::Percent, value: 3 },
            Screen::Toc { page: 0 },
            Screen::Library { page: 0 },
            Screen::Notice,
            Screen::typography(0),
            Screen::typography(1),
            Screen::typography(2),
            Screen::Controls { page: 0 },
            Screen::Controls { page: 1 },
            Screen::ControlKey(Key::Home),
            Screen::Fonts { page: 0 },
            Screen::Typography { page: 0, chosen: Some(Stepped::Size) },
            Screen::Typography { page: 0, chosen: Some(Stepped::LineSpacing) },
            Screen::Typography { page: 1, chosen: Some(Stepped::Margin(Side::Top)) },
            Screen::Typography { page: 1, chosen: Some(Stepped::Margin(Side::Left)) },
            Screen::Typography { page: 1, chosen: Some(Stepped::ParagraphSpacing) },
            Screen::Typography { page: 1, chosen: Some(Stepped::Indent) },
            Screen::Typography { page: 0, chosen: Some(Stepped::Darkness) },
            Screen::Typography { page: 0, chosen: Some(Stepped::Weight) },
            Screen::RuledLines,
            Screen::Stats { page: 0 },
            Screen::StatsGoal,
        ];
        for screen in screens {
            let mut ui = new();
            ui.act(Action::Open(screen));
            assert!(rendered(&mut ui).is_some());
            for y in (0..1216).step_by(50) {
                tap(&mut ui, 300, y);
            }
        }
        // Every screen with a header goes back with its back button.
        let with_header = [
            Screen::Files,
            Screen::Settings,
            Screen::ReaderDefaults,
            Screen::StatusBar { page: 1 },
            Screen::StatusSlot(TOP_LEFT),
            Screen::StatusItem { slot: TOP_LEFT, index: 0 },
            Screen::StatusWidth { slot: TOP_LEFT, index: 0 },
            Screen::StatusAdd { slot: TOP_LEFT, page: 0 },
            Screen::About,
            Screen::DateTime,
            Screen::Net(net::Page::Wifi { page: 0 }),
            Screen::Controls { page: 1 },
            Screen::ControlKey(Key::Next),
            Screen::ControlKey(Key::Power),
            Screen::typography(1),
            Screen::Fonts { page: 0 },
            Screen::Typography { page: 0, chosen: Some(Stepped::Size) },
            Screen::Typography { page: 0, chosen: Some(Stepped::LineSpacing) },
            Screen::Typography { page: 1, chosen: Some(Stepped::Margin(Side::Bottom)) },
            Screen::Typography { page: 1, chosen: Some(Stepped::ParagraphSpacing) },
            Screen::Typography { page: 1, chosen: Some(Stepped::Indent) },
            Screen::Typography { page: 0, chosen: Some(Stepped::Darkness) },
            Screen::Typography { page: 0, chosen: Some(Stepped::Weight) },
            Screen::RuledLines,
            Screen::Stats { page: 0 },
            Screen::StatsGoal,
        ];
        for screen in with_header {
            let mut ui = new();
            ui.act(Action::Open(screen));
            tap(&mut ui, 40, 90);
            assert_eq!(ui.screen(), Screen::Home, "{screen:?}");
        }
    }

    fn battery(percent: u8, charging: bool) -> Option<Battery> {
        Some(Battery { percent, charging })
    }

    #[test]
    fn low_battery_dialog_takes_every_input_until_closed() {
        let mut ui = new();
        rendered(&mut ui);
        ui.set_battery(battery(5, false));
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(5)));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        // The library row on home is under the dialog's background.
        tap(&mut ui, 300, 820);
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(5)));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.overlay(), None, "a key closes it");
        assert_eq!(ui.screen(), Screen::Home, "and does nothing else");
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
    }

    #[test]
    fn the_dialogs_ok_closes_it() {
        let mut ui = new();
        ui.set_battery(battery(4, false));
        // The OK button is the dialog's last row: find it by scanning down.
        let ok = (380..1216).step_by(4).find(|&y| {
            let mut frame = Frame::hit_test(Point::new(342, y));
            screens::overlay::build(&mut frame, Overlay::LowBattery(4), Light::default());
            frame.hit() == Some(Action::CloseOverlay)
        });
        let y = ok.expect("the dialog has an OK button");
        tap(&mut ui, 342, y);
        assert_eq!(ui.overlay(), None);
    }

    #[test]
    fn charging_toast_goes_by_itself_or_with_the_next_input() {
        let mut ui = new();
        ui.tick(1000);
        ui.set_battery(battery(60, false));
        ui.set_battery(battery(60, true));
        assert_eq!(ui.overlay(), Some(Overlay::Charging(60)));
        assert_eq!(ui.deadline(), Some(1000 + TOAST_MS));
        rendered(&mut ui);
        ui.tick(1000 + TOAST_MS - 1);
        assert_eq!(rendered(&mut ui), None);
        ui.tick(1000 + TOAST_MS);
        assert_eq!(ui.overlay(), None);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));

        ui.set_battery(battery(60, false));
        ui.set_battery(battery(61, true));
        tap(&mut ui, 300, 820);
        assert_eq!(ui.overlay(), None);
        assert_eq!(ui.screen(), Screen::Library { page: 0 }, "the tap still opens the library");
    }

    #[test]
    fn plugging_in_replaces_the_low_battery_dialog_with_the_toast() {
        let mut ui = new();
        ui.set_battery(battery(4, false));
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(4)));
        ui.set_battery(battery(4, true));
        assert_eq!(ui.overlay(), Some(Overlay::Charging(4)));
    }

    #[test]
    fn a_new_percent_redraws_and_a_failed_read_does_not() {
        let mut ui = new();
        ui.set_battery(battery(80, false));
        rendered(&mut ui);
        ui.set_battery(None);
        assert_eq!(rendered(&mut ui), None);
        ui.set_battery(battery(79, false));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert_eq!(ui.battery(), battery(79, false));
    }

    fn light_of(ui: &Ui) -> Light {
        ui.light()
    }

    #[test]
    fn pull_down_opens_sets_the_light_and_saves_on_close() {
        let mut ui = new();
        assert_eq!(light_of(&ui), Light::default());
        ui.handle(Event::PullDown);
        assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
        // The header row toggles the light.
        tap(&mut ui, 342, 24 + 40);
        assert!(light_of(&ui).on);
        ui.handle(Event::Key(Key::VolumeUp));
        assert_eq!(light_of(&ui).brightness, 45);
        // Not saved while open: one card write per visit.
        assert_eq!(Device::load(&mut ui.storage).unwrap(), Device::default());
        // A tap below closes it and doesn't reach home.
        tap(&mut ui, 300, 820);
        assert_eq!(ui.overlay(), None);
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(Device::load(&mut ui.storage).unwrap().light, Light { on: true, brightness: 45, warmth: 30 });
        // Restored at the next start.
        let storage = core::mem::take(&mut ui.storage);
        assert_eq!(Ui::new(storage).light(), Light { on: true, brightness: 45, warmth: 30 });
    }

    #[test]
    fn the_tracks_and_steps_set_values_and_turn_the_light_on() {
        let mut ui = new();
        rendered(&mut ui);
        ui.handle(Event::KeyHold(Key::Home));
        assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial), "it appears with an update of its region");
        // Find the warmth track's 100% stop and the brightness -.
        let find = |want: Action| {
            (0..screens::overlay::pull_down_height()).step_by(4).flat_map(|y| (0..684).step_by(4).map(move |x| (x, y))).find(|&(x, y)| {
                let mut frame = Frame::hit_test(Point::new(x, y));
                screens::overlay::build(&mut frame, Overlay::Frontlight, Light::default());
                frame.hit() == Some(want)
            })
        };
        let (x, y) = find(Action::LightSet { warmth: true, value: 100 }).expect("warmth 100% stop");
        tap(&mut ui, x, y);
        assert_eq!(light_of(&ui), Light { on: true, brightness: 40, warmth: 100 });
        let (x, y) = find(Action::LightStep { warmth: false, delta: -5 }).expect("brightness -");
        for _ in 0..20 {
            tap(&mut ui, x, y);
        }
        assert_eq!(light_of(&ui).brightness, 1, "never below 1%");
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        // HOME closes it and goes home as usual.
        ui.handle(Event::Key(Key::Home));
        assert_eq!(ui.overlay(), None);
    }

    #[test]
    fn the_charging_toast_skips_the_open_pull_down_but_the_warning_shows() {
        let mut ui = new();
        ui.set_battery(battery(50, false));
        ui.handle(Event::PullDown);
        ui.set_battery(battery(50, true));
        assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
        ui.set_battery(battery(5, false));
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(5)), "the warning still shows");
    }

    #[test]
    fn a_swipe_down_lower_on_the_screen_still_turns_pages() {
        let mut ui = new();
        ui.handle(Event::Key(Key::Next));
        ui.handle(Event::Swipe(Swipe::Down));
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(ui.overlay(), None);
    }

    /// A target that counts the pixels drawn.
    #[derive(Default)]
    struct Count(usize);

    impl OriginDimensions for Count {
        fn size(&self) -> Size {
            crate::SCREEN_SIZE
        }
    }

    impl DrawTarget for Count {
        type Color = Gray4;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            self.0 += pixels.into_iter().count();
            Ok(())
        }
    }

    #[test]
    fn a_slider_step_redraws_only_the_pull_down() {
        let mut ui = new();
        ui.handle(Event::PullDown);
        let mut full = Count::default();
        let _ = ui.render(&mut full);
        ui.handle(Event::Key(Key::VolumeUp));
        let mut step = Count::default();
        assert_eq!(ui.render(&mut step), Ok(Some(Refresh::Partial)));
        assert!(step.0 * 2 < full.0, "{} pixels for a step, {} for the screen", step.0, full.0);
        // Closing it redraws the screen.
        ui.handle(Event::Swipe(Swipe::Up));
        let mut closed = Count::default();
        let _ = ui.render(&mut closed);
        assert!(closed.0 > step.0);
    }

    /// A change to the UI, in a list of them.
    type Step = fn(&mut Ui);

    /// Each pixel's luma, to compare frames.
    pub(super) struct Pixels(pub(super) Vec<u8>);

    impl Pixels {
        pub(super) fn new() -> Self {
            Self(alloc::vec![0; (crate::SCREEN_SIZE.width * crate::SCREEN_SIZE.height) as usize])
        }
    }

    impl OriginDimensions for Pixels {
        fn size(&self) -> Size {
            crate::SCREEN_SIZE
        }
    }

    impl DrawTarget for Pixels {
        type Color = Gray4;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            let size = crate::SCREEN_SIZE;
            for Pixel(p, c) in pixels {
                if let (Ok(x), Ok(y)) = (u32::try_from(p.x), u32::try_from(p.y))
                    && x < size.width
                    && y < size.height
                {
                    self.0[(y * size.width + x) as usize] = c.luma();
                }
            }
            Ok(())
        }
    }

    /// The whole screen drawn from white, as a render without a kept page.
    pub(super) fn full_frame(ui: &Ui) -> Pixels {
        let mut pixels = Pixels::new();
        let mut frame = Frame::draw(&mut pixels).with_battery(ui.battery());
        screens::build(ui.screen(), &ui.ctx(), &mut frame);
        if let Some(overlay) = ui.overlay {
            screens::overlay::build(&mut Frame::over(&mut pixels), overlay, ui.device.light);
        }
        pixels
    }

    #[test]
    fn the_menu_and_overlays_keep_the_page_and_match_a_full_draw() {
        // What a step rasterizes: nothing, part of the page, or all of it.
        #[derive(Clone, Copy)]
        enum Glyphs {
            None,
            Fewer,
            All,
        }
        let mut ui = reading();
        ui.set_battery(Some(Battery { percent: 50, charging: false }));
        let mut kept = Pixels::new();
        let _ = ui.render(&mut kept);
        // Every glyph drawn is rasterized, so the count below is the draw's size.
        ui.engine().without_glyph_cache();
        let steps: [(&str, Step, Glyphs); 12] = [
            ("menu opens", |ui| ui.act(Action::Menu(true)), Glyphs::None),
            ("go to opens", |ui| ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 })), Glyphs::None),
            ("go to step", |ui| ui.act(Action::GoStep(1)), Glyphs::None),
            ("go to mode", |ui| ui.act(Action::GoMode(GoMode::Percent)), Glyphs::None),
            ("go to closes", |ui| ui.act(Action::Back), Glyphs::Fewer),
            ("pull-down over the menu", |ui| ui.handle(Event::PullDown), Glyphs::None),
            ("pull-down closes", |ui| ui.handle(Event::Swipe(Swipe::Up)), Glyphs::Fewer),
            // A new battery reading redraws the status bar under the menu.
            ("low battery", |ui| ui.set_battery(Some(Battery { percent: 5, charging: false })), Glyphs::All),
            ("low battery closes", |ui| ui.handle(Event::Key(Key::Next)), Glyphs::Fewer),
            ("menu closes", |ui| ui.act(Action::Menu(false)), Glyphs::Fewer),
            ("pull-down over the page", |ui| ui.handle(Event::PullDown), Glyphs::None),
            ("pull-down closes again", |ui| ui.handle(Event::Swipe(Swipe::Up)), Glyphs::Fewer),
        ];
        let page = ui.engine().rasterized();
        let _ = full_frame(&ui);
        let page = ui.engine().rasterized() - page;
        for (name, step, glyphs) in steps {
            step(&mut ui);
            let before = ui.engine().rasterized();
            assert_eq!(ui.render(&mut kept), Ok(Some(Refresh::Partial)), "{name}");
            let drawn = ui.engine().rasterized() - before;
            let expected = match glyphs {
                Glyphs::None => drawn == 0,
                Glyphs::Fewer => drawn > 0 && drawn < page,
                Glyphs::All => drawn == page,
            };
            assert!(expected, "{name}: {drawn} glyphs, {page} on the page");
            assert!(kept.0 == full_frame(&ui).0, "{name}: the frame differs from a full draw");
        }
    }

    /// The draws around the reader's menu, go to and the pull-down: time on
    /// this PC and glyphs rasterized (the device's cost: about 1 s for a
    /// page of glyphs without the glyph cache). A measurement, not a check:
    /// `cargo test -p kinda-ui --release -- --ignored --nocapture overlay_draws`.
    #[test]
    #[ignore = "a benchmark: prints, asserts nothing"]
    fn overlay_draws() {
        extern crate std;
        let mut ui = reading();
        let steps: [(&str, Step); 9] = [
            ("page turn", |ui| ui.act(Action::NextPage)),
            ("menu opens", |ui| ui.act(Action::Menu(true))),
            ("go to opens", |ui| ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }))),
            ("go to step", |ui| ui.act(Action::GoStep(1))),
            ("go to closes", |ui| ui.act(Action::Back)),
            ("menu closes", |ui| ui.act(Action::Menu(false))),
            ("pull-down opens", |ui| ui.handle(Event::PullDown)),
            ("pull-down closes", |ui| ui.handle(Event::Swipe(Swipe::Up))),
            ("page turn", |ui| ui.act(Action::NextPage)),
        ];
        for (name, step) in steps {
            step(&mut ui);
            let engine = ui.engine();
            let before = engine.rasterized();
            let t = std::time::Instant::now();
            let mut target = Count::default();
            let refresh = ui.render(&mut target);
            let us = t.elapsed().as_micros();
            std::println!("{name:>16}: {refresh:?}, {us:>6} us, {:>4} glyphs, {:>7} pixels", engine.rasterized() - before, target.0);
        }
    }

    pub(super) const COVERED: &[u8] = include_bytes!("reader/testdata/cover2.epub");
    const PNG_BOOK: &[u8] = include_bytes!("reader/testdata/cover3.epub");

    /// A picture file: the PNG cover out of the EPUB 3 test book.
    fn png() -> Vec<u8> {
        let mut s = MemStorage::with(&[("/b.epub", PNG_BOOK)]);
        let (zip, info) = crate::reader::epub::info(&mut s, "/b.epub").unwrap();
        zip.read(&mut s, &info.cover.unwrap()).unwrap()
    }

    #[test]
    fn power_asks_to_sleep_and_idle_time_does_too() {
        let mut ui = new();
        ui.tick(1000);
        assert!(!ui.wants_sleep());
        ui.handle(Event::Key(Key::Power));
        assert!(!ui.wants_sleep(), "a short press does nothing");
        ui.handle(Event::KeyHold(Key::Power));
        assert!(ui.wants_sleep());
        // Asked once: if power stays on after the lock screen, the firmware
        // isn't asked again, and the next input wakes it.
        ui.lock();
        assert!(!ui.wants_sleep());
        ui.handle(Event::Key(Key::Next));
        assert_ne!(ui.screen(), Screen::Lock);
        // Under the low battery dialog too.
        ui.show(Overlay::LowBattery(5), None);
        ui.handle(Event::KeyHold(Key::Power));
        assert!(ui.wants_sleep());

        let mut ui = new();
        // Ten minutes by default, counted from the last input.
        ui.tick(5 * 60_000);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.deadline(), Some(15 * 60_000));
        ui.tick(15 * 60_000 - 1);
        assert!(!ui.wants_sleep());
        ui.tick(15 * 60_000);
        assert!(ui.wants_sleep());
        // "Never" has no deadline.
        let mut ui = new();
        ui.act(Action::SetSleepAfter(0));
        ui.tick(24 * 60 * 60_000);
        assert!(!ui.wants_sleep());
        assert_eq!(ui.deadline(), None);
    }

    #[test]
    fn leaving_a_book_clears_its_ghost() {
        let open = || {
            let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED)]));
            ui.open_book("/a.epub");
            assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
            ui
        };
        // From the page, and from a screen opened over it.
        let mut ui = open();
        ui.handle(Event::Key(Key::Home));
        assert_eq!((ui.screen(), rendered(&mut ui)), (Screen::Home, Some(Refresh::Clean)));
        let mut ui = open();
        ui.act(Action::Open(Screen::Settings));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        ui.handle(Event::Key(Key::Home));
        assert_eq!((ui.screen(), rendered(&mut ui)), (Screen::Home, Some(Refresh::Clean)));
        // The menu's close button.
        let mut ui = open();
        ui.act(Action::Menu(true));
        ui.act(Action::CloseBook);
        assert_eq!((ui.screen(), rendered(&mut ui)), (Screen::Home, Some(Refresh::Clean)));
        // No book open: the faster refresh.
        ui.act(Action::Open(Screen::Settings));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        ui.handle(Event::Key(Key::Home));
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
    }

    #[test]
    fn the_lock_screen_shows_the_book_then_a_picture_then_the_art() {
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED)]));
        ui.open_book("/a.epub");
        assert_eq!(ui.screen(), Screen::Reader);
        ui.lock();
        assert_eq!(ui.screen(), Screen::Lock);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        let Some(Lock::Book { cover, percent: 0, page: Some((1, _)), .. }) = &ui.lock else { panic!("{:?}", ui.lock) };
        assert_eq!(cover.size(), crate::SCREEN_SIZE, "crop fills the panel");
        // Any input after it (power wasn't cut) goes back.
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Reader);
        assert!(!ui.wants_sleep());

        // Pictures from /.kinda/sleep/ when set so, the art without any.
        ui.act(Action::SetLock(LockSource::Image));
        ui.lock();
        assert_eq!(ui.lock, Some(Lock::Art));
        ui.handle(Event::Key(Key::Next));
        ui.storage.files.insert(alloc::format!("{SLEEP_DIR}/p.png"), png());
        ui.lock();
        assert!(matches!(ui.lock, Some(Lock::Picture(_))), "{:?}", ui.lock);
        ui.handle(Event::Key(Key::Next));
        ui.act(Action::SetLock(LockSource::Art));
        ui.lock();
        assert_eq!(ui.lock, Some(Lock::Art));
    }

    #[test]
    fn a_book_without_a_cover_falls_back() {
        let tiny: &[u8] = include_bytes!("reader/testdata/tiny3.epub");
        let mut ui = Ui::new(MemStorage::with(&[("/t.epub", tiny)]));
        ui.open_book("/t.epub");
        ui.lock();
        assert_eq!(ui.lock, Some(Lock::Art));
    }

    #[test]
    fn power_settings_save_and_the_picker_goes_back() {
        let mut ui = new();
        ui.act(Action::Open(Screen::Settings));
        ui.act(Action::Open(Screen::Power));
        ui.act(Action::SetCoverFit(Fit::Fit));
        ui.act(Action::Open(Screen::SleepAfter));
        ui.act(Action::SetSleepAfter(30));
        assert_eq!(ui.screen(), Screen::Power);
        let saved = Device::load(&mut ui.storage).unwrap().power;
        assert_eq!((saved.cover, saved.sleep_after_min), (Fit::Fit, 30));
    }

    #[test]
    fn the_refresh_interval_saves_and_comes_back_at_start() {
        let mut ui = new();
        assert_eq!(ui.display(), Display::default());
        ui.act(Action::Open(Screen::Settings));
        ui.act(Action::Open(Screen::Display));
        ui.act(Action::Open(Screen::RefreshEvery));
        ui.act(Action::SetRefreshEvery(15));
        assert_eq!(ui.screen(), Screen::Display);
        // Applied at once: the firmware asks for it before each update.
        assert_eq!(ui.display().refresh_every, 15);
        let ui = Ui::new(ui.storage);
        assert_eq!(ui.display().refresh_every, 15);
    }

    #[test]
    fn a_reader_turn_is_a_turn() {
        let mut ui = reading();
        ui.handle(Event::Key(Key::Next));
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn));
    }

    #[test]
    fn a_turn_covers_a_partial_change_and_a_screen_change_covers_a_turn() {
        assert_eq!(Refresh::Partial.max(Refresh::Turn), Refresh::Turn);
        assert_eq!(Refresh::Turn.max(Refresh::Partial), Refresh::Turn);
        assert_eq!(Refresh::Turn.max(Refresh::Turn), Refresh::Turn);
        // The panel closes and the page turns before a draw: one update.
        assert_eq!(Refresh::LookupClosed.max(Refresh::Turn), Refresh::Turn);
        assert_eq!(Refresh::Turn.max(Refresh::LookupClosed), Refresh::Turn);
        // It closes and opens again: what the first panel covered shows.
        assert_eq!(Refresh::LookupClosed.max(Refresh::Partial), Refresh::LookupClosed);
        assert_eq!(Refresh::Partial.max(Refresh::LookupClosed), Refresh::LookupClosed);
        assert_eq!(Refresh::LookupClosed.max(Refresh::Screen), Refresh::Screen);
        assert_eq!(Refresh::Turn.max(Refresh::Screen), Refresh::Screen);
        assert_eq!(Refresh::Screen.max(Refresh::Turn), Refresh::Screen);
        assert_eq!(Refresh::Partial.max(Refresh::Partial), Refresh::Partial);
        for other in [Refresh::Partial, Refresh::Screen, Refresh::Turn, Refresh::Clean] {
            assert_eq!((Refresh::Clean.max(other), other.max(Refresh::Clean)), (Refresh::Clean, Refresh::Clean));
        }
    }

    #[test]
    fn display_opens_the_pull_down_and_shows_the_new_level() {
        let mut ui = new();
        ui.act(Action::Open(Screen::Settings));
        // Settings' first row is Display; the strip and header take 144 px.
        tap(&mut ui, 342, 144 + 60);
        assert_eq!(ui.screen(), Screen::Display);
        rendered(&mut ui);
        // Its second row, Frontlight.
        tap(&mut ui, 342, 144 + 96 + 48);
        assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
        ui.act(Action::LightToggle);
        ui.handle(Event::Swipe(Swipe::Up));
        assert_eq!((ui.overlay(), ui.screen()), (None, Screen::Display));
        // Closing redraws the screen under it, value row included.
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        assert!(Device::load(&mut ui.storage).unwrap().light.on);
    }

    #[test]
    fn a_late_settings_read_keeps_what_was_changed_since() {
        // device.json can't be read at start (a flaky card).
        let mut ui = super::Ui::new(FailRead(MemStorage::default(), String::from("/.kinda/device.json")));
        ui.set_power(Power { sleep_after_min: 30, ..Power::default() });
        ui.act(Action::Open(Screen::Settings));
        ui.act(Action::Open(Screen::Display));
        ui.act(Action::Open(Screen::RefreshEvery));
        ui.act(Action::SetRefreshEvery(15));
        let picked = Controls::default().with(Slot::Press(Button::VolumeUp), Command::Nothing);
        ui.act(Action::Open(Screen::Controls { page: 0 }));
        ui.act(Action::Open(Screen::ControlPick(Setting::Bind(Slot::Press(Button::VolumeUp)))));
        ui.act(Action::SetControls(picked));
        assert!(!ui.storage.0.files.contains_key("/.kinda/device.json"), "nothing written over the unread file");
        // Now it reads: its light stays, the power and refresh just picked win.
        ui.storage.1.clear();
        let mut card = Device { display: Display { refresh_every: 3 }, ..Device::default() };
        card.light.on = !card.light.on;
        card.save(&mut ui.storage).unwrap();
        ui.set_power(Power { sleep_after_min: 30, cover: Fit::Fit, ..Power::default() });
        let saved = Device::load(&mut ui.storage).unwrap();
        assert_eq!((saved.light.on, saved.power.sleep_after_min, saved.power.cover), (card.light.on, 30, Fit::Fit));
        assert_eq!(saved.display.refresh_every, 15);
        assert_eq!(saved.controls, picked);
    }

    #[test]
    fn a_late_settings_read_keeps_the_fields_not_touched_since() {
        // device.json can't be read at start, so the settings are defaults.
        let mut ui = super::Ui::new(FailRead(MemStorage::default(), String::from("/.kinda/device.json")));
        // One power field and one light field are set while it can't be read.
        ui.act(Action::SetLock(LockSource::Art));
        ui.act(Action::LightToggle);
        assert!(!ui.storage.0.files.contains_key("/.kinda/device.json"), "nothing written over the unread file");
        // The card's file differs from the defaults in every power, light and display field.
        let card = Device {
            power: Power { sleep_after_min: 30, lock: LockSource::Image, cover: Fit::Fit },
            light: Light { on: false, brightness: 75, warmth: 60 },
            display: Display { refresh_every: 15 },
            ..Device::default()
        };
        assert!(card.power.sleep_after_min != Power::default().sleep_after_min && card.power.cover != Power::default().cover);
        assert!(card.display != Display::default());
        assert!(card.light.brightness != Light::default().brightness && card.light.warmth != Light::default().warmth);
        ui.storage.1.clear();
        card.save(&mut ui.storage).unwrap();
        // The next save reads it: only the two fields set since replace the card's.
        ui.save_device();
        let saved = Device::load(&mut ui.storage).unwrap();
        assert_eq!(saved.power, Power { lock: LockSource::Art, ..card.power });
        assert_eq!(saved.light, Light { on: true, ..card.light });
        assert_eq!(saved.display, card.display);
        assert_eq!(ui.device, saved, "the UI shows what the card now holds");
        // A field set back to its old value since still counts as set.
        let mut ui = super::Ui::new(FailRead(MemStorage::default(), String::from("/.kinda/device.json")));
        ui.act(Action::SetLock(LockSource::Art));
        ui.act(Action::SetLock(LockSource::Book));
        ui.storage.1.clear();
        card.save(&mut ui.storage).unwrap();
        ui.save_device();
        assert_eq!(Device::load(&mut ui.storage).unwrap().power, Power { lock: LockSource::Book, ..card.power });
    }

    #[test]
    fn a_late_settings_read_keeps_the_controls_not_touched_since() {
        let mut ui = super::Ui::new(FailRead(MemStorage::default(), String::from("/.kinda/device.json")));
        // One button is bound while the file can't be read.
        let bound = Slot::Press(Button::VolumeUp);
        ui.act(Action::SetControls(Controls::default().with(bound, Command::Nothing)));
        // The card has two areas and every slot on something other than its default.
        let other = |slot: Slot| {
            let default = Controls::default().get(slot);
            *slot.choices().iter().find(|&&c| c != default).expect("every slot has two choices")
        };
        let mut card = Device::default();
        card.controls.layout = Layout::Two;
        card.controls = Slot::ALL.iter().fold(card.controls, |c, &slot| c.with(slot, other(slot)));
        ui.storage.1.clear();
        card.save(&mut ui.storage).unwrap();
        ui.save_device();
        // Only the slot bound since replaces the card's.
        let saved = Device::load(&mut ui.storage).unwrap().controls;
        assert_eq!(saved, card.controls.with(bound, Command::Nothing));
        assert_eq!(saved.layout, Layout::Two);
        // A layout picked since wins, and leaves the card's slots alone.
        let mut ui = super::Ui::new(FailRead(MemStorage::default(), String::from("/.kinda/device.json")));
        ui.act(Action::SetControls(Controls { layout: Layout::Two, ..Controls::default() }));
        ui.act(Action::SetControls(Controls::default()));
        ui.storage.1.clear();
        card.save(&mut ui.storage).unwrap();
        ui.save_device();
        assert_eq!(Device::load(&mut ui.storage).unwrap().controls, Controls { layout: Layout::Three, ..card.controls });
    }

    fn set_controls(ui: &mut Ui, controls: Controls) {
        ui.device.controls = controls;
    }

    /// Default controls with each (slot, command) set.
    fn controls(binds: &[(Slot, Command)]) -> Controls {
        binds.iter().fold(Controls::default(), |c, &(slot, command)| c.with(slot, command))
    }

    /// The contents entry and the page in its chapter.
    fn at(ui: &Ui) -> (Option<usize>, usize) {
        let r = ui.reader().unwrap();
        (r.toc_index(), r.page_in_chapter().0)
    }

    fn title(ui: &Ui) -> Option<&str> {
        ui.reader().unwrap().chapter_title()
    }

    #[test]
    fn the_reader_buttons_do_what_controls_says() {
        let mut ui = reading();
        let start = at(&ui);
        set_controls(&mut ui, controls(&[
            (Slot::Press(Button::Next), Command::Nothing),
            (Slot::Press(Button::VolumeDown), Command::NextChapter),
            (Slot::Press(Button::Prev), Command::PrevChapter),
            (Slot::Press(Button::VolumeUp), Command::NextPage),
        ]));
        // Nothing: the key is ignored, no redraw.
        ui.handle(Event::Key(Key::Next));
        assert_eq!((at(&ui), rendered(&mut ui)), (start, None));
        // Volume up turns forward now.
        ui.handle(Event::Key(Key::VolumeUp));
        assert_eq!(at(&ui), (start.0, start.1 + 1));
        rendered(&mut ui);
        // Next chapter: the next entry's first page, shown as a page turn.
        ui.handle(Event::Key(Key::VolumeDown));
        let second = at(&ui);
        assert_eq!((second.0, title(&ui)), (start.0.map(|i| i + 1), Some("Chapter 2")));
        assert_eq!(rendered(&mut ui), Some(Refresh::Turn), "shown as a page turn");
        // Previous chapter from an entry's first page: the entry before.
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(title(&ui), Some("Chapter 1"));
        // From further in: back to the start of the entry it's in.
        ui.handle(Event::Key(Key::VolumeDown));
        ui.handle(Event::Key(Key::VolumeUp));
        ui.handle(Event::Key(Key::VolumeUp));
        assert_eq!(title(&ui), Some("Chapter 2"));
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(at(&ui), second);
        // Past the last chapter, nothing changes.
        for _ in 0..12 {
            ui.handle(Event::Key(Key::VolumeDown));
        }
        assert_eq!(title(&ui), Some("Chapter 12"));
        let last = at(&ui);
        rendered(&mut ui);
        ui.handle(Event::Key(Key::VolumeDown));
        assert_eq!((at(&ui), rendered(&mut ui)), (last, None));
    }

    #[test]
    fn button_presses_and_holds_run_any_command() {
        let mut ui = reading();
        set_controls(&mut ui, controls(&[
            (Slot::Press(Button::Boot), Command::ReaderMenu),
            (Slot::ButtonHold(Button::Next), Command::NextChapter),
            (Slot::ButtonHold(Button::Boot), Command::Home),
        ]));
        assert!(ui.hold_keys().contains(Key::Next) && ui.hold_keys().contains(Key::Boot) && !ui.hold_keys().contains(Key::Prev));
        // BOOT opens the menu, and again closes it.
        ui.handle(Event::Key(Key::Boot));
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        ui.handle(Event::Key(Key::Boot));
        assert_eq!(ui.screen(), Screen::Reader);
        ui.handle(Event::KeyHold(Key::Next));
        assert_eq!(title(&ui), Some("Chapter 2"));
        ui.handle(Event::KeyHold(Key::Boot));
        assert_eq!(ui.screen(), Screen::Home);
        // Home works anywhere; the menu command does nothing off the reader.
        set_controls(&mut ui, controls(&[(Slot::Press(Button::Boot), Command::ReaderMenu)]));
        ui.handle(Event::Key(Key::Boot));
        assert_eq!((ui.screen(), ui.overlay()), (Screen::Home, None));
        // BOOT still confirms go to, whatever its press does.
        let mut ui = reading();
        set_controls(&mut ui, controls(&[(Slot::Press(Button::Boot), Command::Sleep)]));
        tap(&mut ui, 342, 600);
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        ui.act(Action::GoStep(3));
        ui.handle(Event::Key(Key::Boot));
        assert_eq!((ui.screen(), title(&ui), ui.wants_sleep()), (Screen::Reader, Some("Chapter 4"), false));
    }

    #[test]
    fn a_chapter_key_over_the_menu_closes_it_and_jumps() {
        let mut ui = reading();
        set_controls(&mut ui, controls(&[(Slot::Press(Button::Next), Command::NextChapter)]));
        tap(&mut ui, 342, 600);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        ui.handle(Event::Key(Key::Next));
        assert_eq!((ui.screen(), title(&ui)), (Screen::Reader, Some("Chapter 2")));
        // Nothing over the menu leaves it open.
        set_controls(&mut ui, controls(&[(Slot::Press(Button::Next), Command::Nothing)]));
        tap(&mut ui, 342, 600);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::ReaderMenu);
    }

    #[test]
    fn touch_areas_tap_and_hold_as_set() {
        let mut ui = reading();
        // With one, holding a word looks it up.
        ui.pick_dictionary(None);
        set_controls(&mut ui, controls(&[
            (Slot::Tap(AreaSide::Right), Command::NextChapter),
            (Slot::Hold(Area::Left), Command::PrevChapter),
            (Slot::Hold(Area::Middle), Command::NextPage),
        ]));
        tap(&mut ui, 640, 600);
        assert_eq!(title(&ui), Some("Chapter 2"));
        let second = at(&ui);
        ui.handle(Event::LongPress(Point::new(342, 600)));
        assert_eq!((ui.screen(), at(&ui)), (Screen::Reader, (second.0, second.1 + 1)), "the middle hold turns, no menu");
        ui.handle(Event::LongPress(Point::new(40, 600)));
        assert_eq!(at(&ui), second, "back to the entry's start");
        // The middle tap still opens the menu.
        tap(&mut ui, 342, 600);
        assert_eq!(ui.screen(), Screen::ReaderMenu);
        // Two areas: the middle of the screen is the right half.
        ui.act(Action::Menu(false));
        set_controls(&mut ui, Controls { layout: Layout::Two, ..Controls::default() });
        tap(&mut ui, 400, 600);
        assert_eq!((ui.screen(), at(&ui)), (Screen::Reader, (second.0, second.1 + 1)));
        tap(&mut ui, 300, 600);
        assert_eq!(at(&ui), second);
    }

    #[test]
    fn a_swipe_up_from_the_bottom_opens_the_reader_menu() {
        let mut ui = reading();
        let start = at(&ui);
        for layout in LAYOUTS {
            set_controls(&mut ui, Controls { layout, ..Controls::default() });
            ui.handle(Event::PullUp);
            assert_eq!(ui.screen(), Screen::ReaderMenu, "{layout:?}");
            // Over the menu it does nothing.
            ui.handle(Event::PullUp);
            assert_eq!(ui.screen(), Screen::ReaderMenu);
            ui.act(Action::Menu(false));
        }
        assert_eq!(at(&ui), start, "no page turned");
        // A plain swipe up still turns the page.
        ui.handle(Event::Swipe(Swipe::Up));
        assert_eq!(at(&ui), (start.0, start.1 + 1));
        // Over the pull-down it closes it, as a swipe up does.
        ui.handle(Event::PullDown);
        ui.handle(Event::PullUp);
        assert_eq!((ui.overlay(), ui.screen()), (None, Screen::Reader));
        // In a list it's a swipe up: the next page.
        let mut ui = new();
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        ui.handle(Event::PullUp);
        assert_eq!(ui.screen(), Screen::StatusBar { page: 1 });
    }

    #[test]
    fn chapter_keys_step_the_chapters_of_a_book_without_contents() {
        // No headings: the TXT splits into sections of about 64 KB, at paragraphs.
        let text = "Plain words without a heading anywhere in them go on and on.\n\n".repeat(4000);
        let mut ui = Ui::new(MemStorage::with(&[("/plain.txt", text.as_bytes())]));
        ui.open_book("/plain.txt");
        let chapters = ui.reader().unwrap().book().chapter_count();
        assert!(ui.reader().unwrap().book().toc().is_empty() && chapters >= 3, "{chapters} chapters");
        set_controls(&mut ui, controls(&[(Slot::Press(Button::Prev), Command::PrevChapter), (Slot::Press(Button::Next), Command::NextChapter)]));
        let chapter = |ui: &Ui| ui.reader().unwrap().position().chapter;
        ui.handle(Event::Key(Key::Next));
        assert_eq!((chapter(&ui), at(&ui).1), (1, 0));
        ui.handle(Event::Key(Key::VolumeDown));
        ui.handle(Event::Key(Key::Prev));
        assert_eq!((chapter(&ui), at(&ui).1), (1, 0), "back to the chapter's start");
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(chapter(&ui), 0);
        ui.handle(Event::Key(Key::Prev));
        assert_eq!(chapter(&ui), 0, "nothing before the first");
        for _ in 0..chapters + 2 {
            ui.handle(Event::Key(Key::Next));
        }
        assert_eq!(chapter(&ui) as usize, chapters - 1);
    }

    #[test]
    fn lists_keep_their_paging_whatever_the_buttons_do_in_the_reader() {
        let mut ui = new();
        set_controls(&mut ui, controls(&[
            (Slot::Press(Button::Prev), Command::Nothing),
            (Slot::Press(Button::Next), Command::Home),
            (Slot::Press(Button::VolumeUp), Command::Sleep),
            (Slot::Press(Button::VolumeDown), Command::NextChapter),
        ]));
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::StatusBar { page: 1 });
        ui.handle(Event::Key(Key::VolumeUp));
        assert_eq!((ui.screen(), ui.wants_sleep()), (Screen::StatusBar { page: 0 }, false));
    }

    #[test]
    fn holds_set_to_sleep_or_nothing() {
        let mut ui = new();
        ui.handle(Event::KeyHold(Key::Home));
        assert_eq!((ui.overlay(), ui.wants_sleep()), (Some(Overlay::Frontlight), false), "the default");
        ui.handle(Event::Swipe(Swipe::Up));
        set_controls(&mut ui, controls(&[(Slot::HomeHold, Command::Nothing)]));
        ui.handle(Event::KeyHold(Key::Home));
        assert_eq!((ui.overlay(), ui.wants_sleep(), ui.screen()), (None, false, Screen::Home));
        // The pull-down from a swipe still opens.
        ui.handle(Event::PullDown);
        assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
        // Sleep, even over the pull-down, from HOME or a button.
        set_controls(&mut ui, controls(&[(Slot::ButtonHold(Button::VolumeDown), Command::Sleep)]));
        ui.handle(Event::KeyHold(Key::VolumeDown));
        assert_eq!((ui.overlay(), ui.wants_sleep()), (None, true));
        // Another hold over the pull-down closes it and runs; one set to the
        // frontlight leaves it open.
        let mut ui = new();
        ui.act(Action::Open(Screen::Settings));
        set_controls(&mut ui, controls(&[(Slot::HomeHold, Command::Home), (Slot::ButtonHold(Button::Boot), Command::Frontlight)]));
        ui.handle(Event::PullDown);
        ui.handle(Event::KeyHold(Key::Boot));
        assert_eq!((ui.overlay(), ui.screen()), (Some(Overlay::Frontlight), Screen::Settings));
        ui.handle(Event::KeyHold(Key::Home));
        assert_eq!((ui.overlay(), ui.screen()), (None, Screen::Home));
        // And over the low battery dialog, as holding POWER does.
        let mut ui = new();
        set_controls(&mut ui, controls(&[(Slot::HomeHold, Command::Sleep)]));
        ui.show(Overlay::LowBattery(5), None);
        ui.handle(Event::KeyHold(Key::Home));
        assert_eq!((ui.overlay(), ui.wants_sleep()), (None, true));
    }

    #[test]
    fn a_power_press_set_to_nothing_has_no_effect_at_all() {
        let press = Event::Key(Key::Power);
        let mut ui = new();
        assert!(!ui.hold_keys().contains(Key::Power), "`Gestures` doesn't report it");
        rendered(&mut ui);
        for overlay in [Overlay::Charging(50), Overlay::Frontlight, Overlay::LowBattery(5)] {
            ui.show(overlay, None);
            rendered(&mut ui);
            ui.handle(press);
            assert_eq!((ui.overlay(), rendered(&mut ui)), (Some(overlay), None));
            ui.close_overlay();
        }
        // The sleep timer still counts from the start.
        ui.tick(5 * 60_000);
        ui.handle(press);
        assert_eq!(ui.deadline(), Some(10 * 60_000));
        ui.lock();
        ui.handle(press);
        assert_eq!(ui.screen(), Screen::Lock);
    }

    #[test]
    fn a_power_press_runs_its_command_on_every_screen() {
        let press = Event::Key(Key::Power);
        let mut ui = reading();
        set_controls(&mut ui, controls(&[(Slot::PowerPress, Command::NextPage)]));
        let start = at(&ui);
        ui.handle(press);
        assert_eq!(at(&ui), (start.0, start.1 + 1));
        // Go to, whose keys step the value otherwise.
        ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
        let go_to = ui.screen();
        assert!(matches!(go_to, Screen::GoTo { .. }));
        ui.handle(press);
        assert_eq!(ui.screen(), go_to, "no page to turn, and no step");
        set_controls(&mut ui, controls(&[(Slot::PowerPress, Command::Sleep)]));
        ui.handle(press);
        assert!(ui.wants_sleep());
        let mut ui = new();
        ui.act(Action::Open(Screen::Settings));
        set_controls(&mut ui, controls(&[(Slot::PowerPress, Command::Home)]));
        assert!(ui.hold_keys().contains(Key::Power), "off the reader too");
        ui.handle(press);
        assert_eq!(ui.screen(), Screen::Home);
        set_controls(&mut ui, controls(&[(Slot::PowerPress, Command::Frontlight)]));
        ui.handle(press);
        assert_eq!(ui.overlay(), Some(Overlay::Frontlight));
        // Holding POWER sleeps whatever the press does.
        ui.handle(Event::KeyHold(Key::Power));
        assert!(ui.wants_sleep());
    }

    #[test]
    fn a_power_press_over_the_dialog_and_the_pull_down() {
        // The command, the overlay, then the overlay left, whether it
        // sleeps, and the screen after.
        let low = Overlay::LowBattery(5);
        let light = Overlay::Frontlight;
        let cases = [
            (Command::Sleep, low, None, true, Screen::Settings),
            (Command::Sleep, light, None, true, Screen::Settings),
            // The dialog closes as on any key, and nothing else happens.
            (Command::Home, low, None, false, Screen::Settings),
            (Command::Frontlight, low, None, false, Screen::Settings),
            // The pull-down does what a hold set to the same command does.
            (Command::Home, light, None, false, Screen::Home),
            (Command::Frontlight, light, Some(light), false, Screen::Settings),
            (Command::NextPage, light, None, false, Screen::Settings),
        ];
        for (command, over, left, sleeps, screen) in cases {
            let mut ui = new();
            ui.act(Action::Open(Screen::Settings));
            set_controls(&mut ui, controls(&[(Slot::PowerPress, command), (Slot::HomeHold, command)]));
            ui.show(over, None);
            ui.handle(Event::Key(Key::Power));
            assert_eq!((ui.overlay(), ui.wants_sleep(), ui.screen()), (left, sleeps, screen), "{command:?} over {over:?}");
            if over == light {
                let mut held = new();
                held.act(Action::Open(Screen::Settings));
                set_controls(&mut held, ui.device.controls);
                held.show(over, None);
                held.handle(Event::KeyHold(Key::Home));
                assert_eq!((held.overlay(), held.wants_sleep(), held.screen()), (left, sleeps, screen), "held: {command:?}");
            }
        }
    }

    #[test]
    fn only_holds_that_work_here_make_a_button_wait_for_release() {
        let mut ui = reading();
        set_controls(&mut ui, controls(&[(Slot::ButtonHold(Button::Next), Command::NextChapter), (Slot::ButtonHold(Button::Prev), Command::ReaderMenu), (Slot::ButtonHold(Button::Boot), Command::Sleep)]));
        let keys = ui.hold_keys();
        assert!(keys.contains(Key::Next) && keys.contains(Key::Prev) && keys.contains(Key::Boot), "all work in the reader");
        // Off the reader, navigation and menu holds do nothing: those
        // buttons act on the way down again.
        ui.handle(Event::Key(Key::Home));
        let keys = ui.hold_keys();
        assert!(!keys.contains(Key::Next) && !keys.contains(Key::Prev) && keys.contains(Key::Boot));
    }

    /// Where on `ui`'s screen a tap does `action`, if anywhere.
    fn find_tap(ui: &Ui, action: Action) -> Option<Point> {
        (0..1216).step_by(8).map(|y| Point::new(300, y)).find(|&p| {
            let mut frame = Frame::hit_test(p);
            screens::build(ui.screen(), &ui.ctx(), &mut frame);
            frame.hit() == Some(action)
        })
    }

    #[test]
    fn a_pick_on_the_controls_screen_saves_and_goes_back() {
        let mut ui = new();
        ui.act(Action::Open(Screen::Settings));
        let row = find_tap(&ui, Action::Open(Screen::Controls { page: 0 })).expect("the Controls row");
        ui.handle(Event::Tap(row));
        assert_eq!(ui.screen(), Screen::Controls { page: 0 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        // Every row opens its picker, on its page; NEXT pages the screen.
        let open = |setting| Action::Open(Screen::ControlPick(setting));
        for setting in [Setting::Layout, Setting::Bind(Slot::Tap(AreaSide::Left)), Setting::Bind(Slot::Hold(Area::Middle)), Setting::Bind(Slot::Hold(Area::Right))] {
            assert!(find_tap(&ui, open(setting)).is_some(), "{setting:?}");
        }
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Controls { page: 1 });
        // Each key's row opens its screen, whose rows open the pickers of
        // what the user sets.
        let keys: [(Key, &[Slot]); 7] = [
            (Key::Prev, &[Slot::Press(Button::Prev), Slot::ButtonHold(Button::Prev)]),
            (Key::Next, &[Slot::Press(Button::Next), Slot::ButtonHold(Button::Next)]),
            (Key::VolumeUp, &[Slot::Press(Button::VolumeUp), Slot::ButtonHold(Button::VolumeUp)]),
            (Key::VolumeDown, &[Slot::Press(Button::VolumeDown), Slot::ButtonHold(Button::VolumeDown)]),
            (Key::Home, &[Slot::HomeHold]),
            (Key::Power, &[Slot::PowerPress]),
            (Key::Boot, &[Slot::Press(Button::Boot), Slot::ButtonHold(Button::Boot)]),
        ];
        for (key, slots) in keys {
            assert_eq!(ui.screen(), Screen::Controls { page: 1 });
            ui.handle(Event::Tap(find_tap(&ui, Action::Open(Screen::ControlKey(key))).unwrap_or_else(|| panic!("{key:?}"))));
            assert_eq!(ui.screen(), Screen::ControlKey(key));
            for &slot in slots {
                assert!(find_tap(&ui, open(Setting::Bind(slot))).is_some(), "{slot:?}");
            }
            if key != Key::Boot {
                ui.act(Action::Back);
            }
        }
        // A button picker offers every command; a pick saves and goes back
        // to the key.
        let pick = Screen::ControlPick(Setting::Bind(Slot::ButtonHold(Button::Boot)));
        ui.handle(Event::Tap(find_tap(&ui, Action::Open(pick)).unwrap()));
        assert_eq!(ui.screen(), pick);
        rendered(&mut ui);
        let home = controls(&[(Slot::ButtonHold(Button::Boot), Command::Home)]);
        ui.handle(Event::Tap(find_tap(&ui, Action::SetControls(home)).unwrap()));
        assert_eq!(ui.screen(), Screen::ControlKey(Key::Boot));
        assert_eq!(Device::load(&mut ui.storage).unwrap().controls, home);
        // A touch area picker offers navigation only.
        ui.act(Action::Open(Screen::ControlPick(Setting::Bind(Slot::Tap(AreaSide::Right)))));
        assert!(find_tap(&ui, Action::SetControls(home.with(Slot::Tap(AreaSide::Right), Command::Home))).is_none());
        let chapter = home.with(Slot::Tap(AreaSide::Right), Command::NextChapter);
        ui.handle(Event::Tap(find_tap(&ui, Action::SetControls(chapter)).unwrap()));
        // The layout picker.
        ui.act(Action::Open(Screen::ControlPick(Setting::Layout)));
        let two = Controls { layout: Layout::Two, ..chapter };
        ui.handle(Event::Tap(find_tap(&ui, Action::SetControls(two)).unwrap()));
        assert_eq!(Device::load(&mut ui.storage).unwrap().controls, two);
        // Two areas: no middle hold row.
        ui.act(Action::Open(Screen::Controls { page: 0 }));
        assert!(find_tap(&ui, open(Setting::Bind(Slot::Hold(Area::Middle)))).is_none());
        assert!(find_tap(&ui, open(Setting::Bind(Slot::Hold(Area::Right)))).is_some());
    }

    /// A card with two books in folders, the library open and indexed.
    pub(super) fn with_library() -> Ui {
        let mut ui = Ui::new(MemStorage::with(&[("/Novels/a.epub", COVERED), ("/Classics/b.epub", PNG_BOOK), ("/c.txt", b"text")]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        // Indexing and covers run a step per tick while the library shows.
        let mut ms = 0;
        while ui.deadline().is_some_and(|d| d <= ms) {
            ui.tick(ms);
            ui.work();
            ms += 20;
        }
        ui
    }

    pub(super) fn library(ui: &Ui) -> &Library {
        ui.library.as_ref().unwrap().as_ref().unwrap()
    }

    #[test]
    fn the_indexing_popup_comes_after_the_first_draw_and_goes_when_done() {
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED), ("/b.txt", b"text")]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        assert!(!ui.library_page.popup, "the list with empty covers draws first");
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert!(ui.work());
        assert!(ui.library_page.popup);
        assert_eq!(rendered(&mut ui), Some(Refresh::Partial));
        // While it's up, a tap on a book does nothing.
        tap(&mut ui, 300, 2 + 48 + 96 + 96 + 54);
        assert_eq!(ui.screen(), Screen::Library { page: 0 });
        while ui.work() {}
        assert!(!ui.library_page.popup);
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(ui.library_page.books.iter().filter(|b| b.cover.is_some()).count(), 1);
        // The next time, all is cached: no popup, covers at once.
        ui.act(Action::Back);
        ui.act(Action::Open(Screen::Library { page: 0 }));
        assert!(!ui.work());
        assert_eq!(ui.library_page.books.iter().filter(|b| b.cover.is_some()).count(), 1);
        // A cover gone from the cache (evicted) is made again, with the popup.
        let thumbs: Vec<String> = ui.storage.files.keys().filter(|p| p.starts_with("/.kinda/covers/")).cloned().collect();
        for path in thumbs {
            ui.storage.files.remove(&path);
        }
        ui.act(Action::Back);
        ui.act(Action::Open(Screen::Library { page: 0 }));
        assert!(ui.work() && ui.modal());
        while ui.work() {}
        assert_eq!(ui.library_page.books.iter().filter(|b| b.cover.is_some()).count(), 1);
    }

    #[test]
    fn a_cover_that_cannot_be_decoded_doesnt_bring_the_popup_back() {
        let bad: &[u8] = include_bytes!("reader/testdata/cover-bad.epub");
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED), ("/bad.epub", bad)]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        while ui.work() {}
        assert!(!ui.modal());
        // The page refill after indexing finds its "no cover" mark: no requeue.
        assert!(!ui.work(), "nothing queued again");
        ui.act(Action::Back);
        ui.act(Action::Open(Screen::Library { page: 0 }));
        assert!(!ui.work());
    }

    #[test]
    fn leaving_mid_index_and_coming_back_draws_the_page_before_the_popup() {
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED), ("/b.txt", b"text"), ("/c.txt", b"t")]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        ui.work();
        ui.work();
        assert!(ui.modal());
        // Keys don't page under the popup.
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Library { page: 0 });
        ui.handle(Event::Key(Key::Home));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        assert!(!ui.modal(), "the page with empty covers first");
        assert!(ui.work() && ui.modal());
    }

    #[test]
    fn the_library_indexes_and_makes_covers_between_inputs() {
        let ui = with_library();
        assert_eq!(library(&ui).indexing(), None);
        assert_eq!(ui.library_page.books.len(), 3);
        assert!(!ui.library_page.popup);
        assert_eq!(ui.library_page.books.iter().filter(|b| b.cover.is_some()).count(), 2, "the TXT has none");
        assert!(ui.library_page.books.iter().all(|b| b.status == Status::New));
        assert_eq!(ui.deadline(), Some(10 * 60_000), "nothing left but the sleep time");
    }

    #[test]
    fn pickers_sort_and_filter_and_close_on_a_tap_outside() {
        let mut ui = with_library();
        ui.act(Action::Open(Screen::LibraryPick(Pick::Sort)));
        // The menu's rows win over the library under them: the second is Title.
        tap(&mut ui, 300, 236 + 2 + 96 + 48);
        assert_eq!((ui.screen(), library(&ui).sort), (Screen::Library { page: 0 }, Sort::Title));
        ui.act(Action::Open(Screen::LibraryPick(Pick::Folder)));
        tap(&mut ui, 600, 1100);
        assert_eq!(ui.screen(), Screen::Library { page: 0 });
        ui.act(Action::Open(Screen::LibraryPick(Pick::Folder)));
        ui.act(Action::SetFolder(Some(1)));
        assert_eq!(ui.library_page.books.len(), 1);
        let only = library(&ui).book(usize::from(ui.library_page.books[0].book)).unwrap();
        assert_eq!(only.folder(), "Novels");
    }

    #[test]
    fn details_mark_finished_and_unread() {
        let mut ui = with_library();
        let i = u16::try_from(library(&ui).find("/Novels/a.epub").unwrap()).unwrap();
        // A long press on its row: rows start under the filters, 108 px each.
        let row = ui.library_page.books.iter().position(|b| b.book == i).unwrap();
        ui.handle(Event::LongPress(Point::new(300, 2 + 48 + 96 + 96 + i32::try_from(row).unwrap() * 108 + 54)));
        rendered(&mut ui);
        assert_eq!(ui.screen(), Screen::Book { book: i });
        assert!(ui.details.as_ref().unwrap().cover.is_some());
        ui.act(Action::MarkFinished(i));
        assert_eq!(ui.details.as_ref().unwrap().status, Status::Done);
        assert!(progress::load(&mut ui.storage, "/Novels/a.epub").unwrap().finished);
        // Reading it again keeps it finished, and the lock screen skips it.
        ui.act(Action::OpenBook(i));
        rendered(&mut ui);
        ui.act(Action::Back);
        assert!(progress::load(&mut ui.storage, "/Novels/a.epub").unwrap().finished);
        assert!(!matches!(ui.lock_view(), Lock::Book { .. }));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        ui.act(Action::Details(i));
        ui.act(Action::MarkUnread(i));
        assert_eq!(ui.details.as_ref().unwrap().status, Status::New);
        assert!(progress::load(&mut ui.storage, "/Novels/a.epub").is_none());
        assert!(ui.reader.is_none(), "the open book was closed, not saved again");
        assert!(!progress::load_state(&mut ui.storage).recent.contains(&String::from("/Novels/a.epub")));
    }

    #[test]
    fn deleting_a_book_removes_it_and_goes_back_to_the_library() {
        let mut ui = with_library();
        let i = u16::try_from(library(&ui).find("/c.txt").unwrap()).unwrap();
        ui.act(Action::Details(i));
        ui.act(Action::Open(Screen::DeleteBook { book: i }));
        // Cancel keeps it.
        ui.act(Action::Back);
        assert_eq!(ui.screen(), Screen::Book { book: i });
        ui.act(Action::Open(Screen::DeleteBook { book: i }));
        ui.act(Action::DeleteBook(i));
        assert_eq!(ui.screen(), Screen::Library { page: 0 });
        assert!(!ui.storage.files.contains_key("/c.txt"));
        assert_eq!((library(&ui).len(), ui.library_page.books.len()), (2, 2));
    }

    /// Fails every read of one path, as a flaky card would.
    pub(super) struct FailRead(pub(super) MemStorage, pub(super) String);

    impl Storage for FailRead {
        fn books(&mut self) -> Result<Vec<String>, StorageError> {
            self.0.books()
        }
        fn fonts(&mut self) -> Result<Vec<String>, StorageError> {
            self.0.fonts()
        }
        fn files(&mut self, dir: &str, keep: fn(&str) -> bool, max: usize) -> Result<Vec<String>, StorageError> {
            self.0.files(dir, keep, max)
        }
        fn remove(&mut self, path: &str) -> Result<(), StorageError> {
            self.0.remove(path)
        }
        fn size(&mut self, path: &str) -> Result<u64, StorageError> {
            if path == self.1 { Err(StorageError::Io) } else { self.0.size(path) }
        }
        fn read_at(&mut self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, StorageError> {
            self.0.read_at(path, offset, buf)
        }
        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), StorageError> {
            self.0.write(path, data)
        }
    }

    #[test]
    fn mark_finished_never_writes_over_a_place_it_could_not_read() {
        let place = progress::Saved { path: String::from("/a.txt"), chapter: 3, offset: 99, progress: 0.6, finished: false, read_at: None };
        let mut card = MemStorage::with(&[("/a.txt", b"text")]);
        progress::write(&mut card, &place).unwrap();
        let mut ui = super::Ui::new(FailRead(card, String::new()));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        ui.storage.1 = progress::progress_path("/a.txt");
        ui.act(Action::MarkFinished(0));
        assert_eq!(ui.screen(), Screen::Notice);
        ui.storage.1 = String::new();
        assert_eq!(progress::load(&mut ui.storage, "/a.txt"), Some(place));
    }

    #[test]
    fn deleting_a_book_keeps_the_others_covers_their_own() {
        let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED), ("/b.epub", PNG_BOOK), ("/c.txt", b"text")]));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        let mut ms = 0;
        while ui.deadline().is_some_and(|d| d <= ms) {
            ui.tick(ms);
            ui.work();
            ms += 20;
        }
        let cover_of = |ui: &Ui, path: &str| {
            let i = library(ui).find(path).unwrap();
            ui.library_page.books.iter().find(|b| usize::from(b.book) == i).unwrap().cover.clone()
        };
        let b_cover = cover_of(&ui, "/b.epub");
        let a = u16::try_from(library(&ui).find("/a.epub").unwrap()).unwrap();
        ui.act(Action::Details(a));
        ui.act(Action::DeleteBook(a));
        while ui.deadline().is_some_and(|d| d <= ms) {
            ui.tick(ms);
            ui.work();
            ms += 20;
        }
        assert_eq!(cover_of(&ui, "/b.epub"), b_cover);
    }
}
