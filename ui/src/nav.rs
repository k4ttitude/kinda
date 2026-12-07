//! Screens and navigation: a stack of screens, what each input does to it,
//! and which kind of refresh the change needs.
//!
//! Rules from the design spec: HOME goes home from anywhere, every screen
//! works by touch alone, lists are paged (PREV, NEXT, the volume keys and
//! swipes turn pages), and taps change only black and white pixels.

use alloc::{string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use crate::{
    Key,
    input::{Event, Swipe},
    reader::{OpenError, Position, Reader, layout::Settings, progress},
    ruled,
    stats::{self, Event as StatsEvent, Timestamp, Tracker},
    screens::{self, Ctx, Recent},
    storage::{self, Storage, StorageError},
    strings as s,
    view::Frame,
};

/// Every screen Kinda can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Home; page 0 is the main page, page 1 the "..." page.
    Home { page: u8 },
    Settings,
    ReaderDefaults,
    /// Status bar settings with the exercise 1 preview; two pages.
    StatusBar { page: u8 },
    /// The open book.
    Reader,
    /// The reader menu over the page (`07-reader-menu.html`).
    ReaderMenu,
    /// Go to a chapter or a percent, over the menu (`07-reader-goto.html`).
    /// `value` is a contents entry (or a chapter, for a book without
    /// contents), or a percent.
    GoTo { mode: GoMode, value: u16 },
    /// The table of contents, `TOC_ROWS` entries per page (`08-toc.html`).
    Toc { page: u16 },
    /// Every book on the card, `LIBRARY_ROWS` per page. An interim list until
    /// M4 builds the library with covers.
    Library { page: u16 },
    /// A message, such as why a book didn't open.
    Notice,
    /// A screen that a later milestone builds.
    Stub(Stub),
}

/// What the go-to dialog picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoMode {
    /// A contents entry, or a chapter when the book has no contents. The
    /// dialog opens on this: it's what people use most.
    Chapter,
    Percent,
}

/// Screens not built in M1. Each shows what's coming and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stub {
    Stats,
    FileBrowser,
    FileTransfer,
    Display,
    Typography,
    Controls,
    Power,
    WiFi,
    Fonts,
    About,
    StatusBarOption,
    RuledLines,
}

impl Screen {
    /// How many pages the screen has.
    pub const fn pages(self) -> u8 {
        match self {
            Screen::Home { .. } | Screen::StatusBar { .. } => 2,
            _ => 1,
        }
    }

    const fn page(self) -> u8 {
        match self {
            Screen::Home { page } | Screen::StatusBar { page } => page,
            _ => 0,
        }
    }

    const fn with_page(self, page: u8) -> Self {
        match self {
            Screen::Home { .. } => Screen::Home { page },
            Screen::StatusBar { .. } => Screen::StatusBar { page },
            other => other,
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
    /// Open the library's book at this index.
    OpenBook(u16),
    /// Open the recent book at this index (0: the current book).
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
    /// A tap that lands on something with no action (a bar, a dialog's
    /// background), so it doesn't reach what's under it.
    Nothing,
}

/// How the panel should show a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// Black-and-white changes: a fast update of the changed pixels. The
    /// reader menu and go to appear and go this way. Note for grayscale
    /// waveforms: uncovering the page under them redraws anti-aliased text
    /// with a fast update, which shows it black and white until the next
    /// full update; the firmware should then treat an uncover as a full
    /// update of the text area.
    Partial,
    /// A different screen, which may bring grays: once the panel has
    /// grayscale waveforms, a full update.
    Screen,
}

impl Refresh {
    /// The refresh that covers both `self` and `other`.
    const fn max(self, other: Refresh) -> Refresh {
        match (self, other) {
            (Refresh::Partial, Refresh::Partial) => Refresh::Partial,
            _ => Refresh::Screen,
        }
    }
}

/// Deepest the screen stack goes. Opening more drops the oldest above home.
const MAX_DEPTH: usize = 8;

/// Library rows per page.
pub const LIBRARY_ROWS: usize = 8;
/// Contents rows per page (96 px rows between the header and the pager).
pub const TOC_ROWS: usize = 10;
/// Recent books home shows: the current one and four covers.
const RECENT_SHOWN: usize = 5;

/// The whole UI: the screen stack, what still needs drawing, and the open
/// book.
pub struct Ui<S: Storage> {
    /// Never empty; the bottom is always home.
    stack: Vec<Screen>,
    dirty: Option<Refresh>,
    storage: S,
    settings: Settings,
    reader: Option<Reader>,
    /// The books on the card, read when the library first opens.
    library: Option<Result<Vec<String>, StorageError>>,
    recent: Vec<Recent>,
    /// What `Screen::Notice` says.
    notice: String,
    /// Ruled Lines settings (exercise 2); off until changed.
    ruled: ruled::Settings,
    /// Reading Stats (exercise 3), once written.
    stats: Option<Tracker>,
    /// The time from the RTC, `None` while unset.
    now: Option<Timestamp>,
    /// A stats session is open: `Opened` was sent without `Closed`.
    session: bool,
}

impl<S: Storage> Ui<S> {
    /// Starts on home, with the whole screen to draw.
    pub fn new(storage: S) -> Self {
        let mut stack = Vec::with_capacity(MAX_DEPTH);
        stack.push(Screen::Home { page: 0 });
        let mut ui = Self {
            stack,
            dirty: Some(Refresh::Screen),
            storage,
            settings: Settings::default(),
            reader: None,
            library: None,
            recent: Vec::new(),
            notice: String::new(),
            ruled: ruled::Settings::default(),
            stats: None,
            now: None,
            session: false,
        };
        ui.load_stats();
        ui.load_recent();
        ui
    }

    /// The recent books with their saved progress, for home.
    fn load_recent(&mut self) {
        let state = progress::load_state(&mut self.storage);
        self.recent = state
            .recent
            .into_iter()
            .take(RECENT_SHOWN)
            .map(|path| {
                let progress = progress::load(&mut self.storage, &path).map_or(0.0, |s| s.progress);
                let title = match &self.reader {
                    Some(r) if r.book().path == path => r.book().title.clone(),
                    _ => String::from(storage::stem(&path)),
                };
                Recent { path, title, progress }
            })
            .collect();
    }

    /// Saves what changed: the reading position, every few page turns while
    /// reading and at once elsewhere. Call it after the panel shows an
    /// update, so a page turn isn't slowed by the card.
    pub fn persist(&mut self) {
        let reading = self.screen() == Screen::Reader;
        self.save(!reading);
    }

    /// Saves everything now, before power-off.
    pub fn flush(&mut self) {
        self.save(true);
    }

    /// The device is about to sleep (power off): tells Reading Stats, saves
    /// everything and closes the card. Call it last: the card stays closed.
    pub fn sleep(&mut self) {
        self.load_stats();
        let at = self.now;
        if let Some(stats) = &mut self.stats {
            stats.record(StatsEvent::Sleeping { at }, &mut self.storage);
        }
        self.session = false;
        self.flush();
        self.storage.close();
    }

    /// The time of day from the RTC, `None` while it isn't set. Reading
    /// Stats stamps events with it.
    pub fn set_time(&mut self, now: Option<Timestamp>) {
        self.now = now;
    }

    /// Loads Reading Stats once the card can be read; until then events are
    /// dropped rather than saved over the history on the card.
    fn load_stats(&mut self) {
        if stats::IMPLEMENTED && self.stats.is_none() {
            self.stats = Tracker::load(&mut self.storage).ok();
        }
    }

    /// Opens or closes the stats session as the reader appears or goes.
    fn sync_session(&mut self) {
        self.load_stats();
        // Reading while the reader page is anywhere on the stack: a detour to
        // the status bar settings from the menu isn't a new session.
        let reading = self.stack.contains(&Screen::Reader);
        let Ui { stats: Some(stats), reader: Some(reader), storage, now, session, .. } = self else { return };
        if reading != *session {
            let book = reader.book().path.as_str();
            let event = if reading { StatsEvent::Opened { book, at: *now } } else { StatsEvent::Closed { book, at: *now } };
            stats.record(event, storage);
            *session = reading;
        }
    }

    fn save(&mut self, force: bool) {
        if let Some(reader) = &mut self.reader {
            // A failed save keeps the position marked unsaved for the next try.
            let _ = reader.save(&mut self.storage, force);
        }
    }

    /// The open book, if any.
    pub fn reader(&self) -> Option<&Reader> {
        self.reader.as_ref()
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            reader: self.reader.as_ref(),
            library: self.library.as_ref().map(|l| l.as_deref()),
            recent: &self.recent,
            notice: &self.notice,
            ruled: &self.ruled,
        }
    }

    /// The screen on top.
    pub fn screen(&self) -> Screen {
        *self.stack.last().expect("the stack always holds home")
    }

    /// Acts on one input event.
    pub fn handle(&mut self, event: Event) {
        self.handle_event(event);
        self.sync_session();
    }

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(Key::Home) => self.home(),
            // In go to, the keys step the value: up and next add.
            Event::Key(Key::VolumeUp | Key::Next) if matches!(self.screen(), Screen::GoTo { .. }) => self.act(Action::GoStep(1)),
            Event::Key(Key::VolumeDown | Key::Prev) if matches!(self.screen(), Screen::GoTo { .. }) => self.act(Action::GoStep(-1)),
            Event::Key(Key::Boot) if matches!(self.screen(), Screen::GoTo { .. }) => self.act(Action::GoConfirm),
            Event::Key(Key::Prev | Key::VolumeUp) | Event::Swipe(Swipe::Right | Swipe::Down) => self.turn(-1),
            Event::Key(Key::Next | Key::VolumeDown) | Event::Swipe(Swipe::Left | Swipe::Up) => self.turn(1),
            Event::Tap(point) => {
                let mut frame = Frame::hit_test(point);
                screens::build(self.screen(), &self.ctx(), &mut frame);
                if let Some(action) = frame.hit() {
                    self.act(action);
                }
            }
            // POWER is the firmware's (sleep, power-off). BOOT confirms go to,
            // above. Holds and long presses are kept for later shortcuts
            // (hold HOME: frontlight pull-down).
            Event::Key(Key::Power | Key::Boot) | Event::KeyHold(_) | Event::LongPress(_) => {}
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Open(screen) => self.open(screen),
            Action::Back => {
                if self.stack.len() > 1 {
                    // Closing go to uncovers the menu: a fast update.
                    let overlay = matches!(self.screen(), Screen::GoTo { .. });
                    self.stack.pop();
                    self.arrived();
                    self.mark(if overlay { Refresh::Partial } else { Refresh::Screen });
                }
            }
            Action::Nothing => {}
            Action::PrevPage => self.turn(-1),
            Action::NextPage => self.turn(1),
            Action::OpenBook(i) => {
                let path = self.library.as_ref().and_then(|l| l.as_ref().ok()).and_then(|l| l.get(usize::from(i))).cloned();
                if let Some(path) = path {
                    self.open_book(&path);
                }
            }
            Action::OpenRecent(i) => match self.recent.get(usize::from(i)).map(|r| r.path.clone()) {
                Some(path) => self.open_book(&path),
                None => self.open(Screen::Library { page: 0 }),
            },
            // The menu opens and closes over the page with a fast update of
            // its own area (design rule 3).
            Action::Menu(true) => {
                if self.screen() == Screen::Reader {
                    self.push(Screen::ReaderMenu);
                    self.mark(Refresh::Partial);
                }
            }
            Action::Menu(false) => {
                self.back_to_reader();
                self.mark(Refresh::Partial);
            }
            Action::CloseBook => {
                while matches!(self.screen(), Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. }) {
                    self.stack.pop();
                }
                self.arrived();
                self.mark(Refresh::Screen);
            }
            Action::GoMode(mode) => {
                if let Screen::GoTo { mode: old, .. } = self.screen()
                    && old != mode
                {
                    let value = self.go_to_start(mode);
                    *self.stack.last_mut().expect("never empty") = Screen::GoTo { mode, value };
                    self.mark(Refresh::Partial);
                }
            }
            Action::GoStep(delta) => {
                if let Screen::GoTo { mode, value } = self.screen() {
                    let max = self.go_to_max(mode);
                    let next = value.saturating_add_signed(delta).min(max);
                    if next != value {
                        *self.stack.last_mut().expect("never empty") = Screen::GoTo { mode, value: next };
                        self.mark(Refresh::Partial);
                    }
                }
            }
            Action::GoConfirm => {
                if let Screen::GoTo { mode, value } = self.screen()
                    && value == self.go_to_start(mode)
                {
                    // Nothing changed: stay on this page, not the entry's start.
                    self.back_to_reader();
                    self.mark(Refresh::Partial);
                    return;
                }
                if let (Screen::GoTo { mode, value }, Some(reader)) = (self.screen(), &mut self.reader) {
                    let has_toc = !reader.book().toc().is_empty();
                    let result = match mode {
                        GoMode::Chapter if has_toc => reader.go_to_toc(&mut self.storage, usize::from(value)),
                        GoMode::Chapter => reader.go_to(&mut self.storage, Position { chapter: u32::from(value), offset: 0 }),
                        GoMode::Percent => reader.go_to_progress(&mut self.storage, f32::from(value) / 100.0),
                    };
                    self.after_jump(result);
                }
            }
            Action::TocEntry(i) => {
                if let Some(reader) = &mut self.reader {
                    let result = reader.go_to_toc(&mut self.storage, usize::from(i));
                    self.after_jump(result);
                }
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
        if result.is_err() {
            self.notice = String::from(s::CARD_ERROR);
            self.open(Screen::Notice);
        }
        self.mark(Refresh::Screen);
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
        // Go to and the contents start where the reader is; go to appears
        // over the menu with a fast update.
        let screen = match screen {
            Screen::GoTo { mode, .. } => {
                self.push(Screen::GoTo { mode, value: self.go_to_start(mode) });
                self.mark(Refresh::Partial);
                return;
            }
            Screen::Toc { .. } => {
                let current = self.reader.as_ref().and_then(Reader::toc_index).unwrap_or(0);
                Screen::Toc { page: (current / TOC_ROWS) as u16 }
            }
            other => other,
        };
        if let Screen::Library { .. } = screen
            && !matches!(self.library, Some(Ok(_)))
        {
            self.library = Some(self.storage.books());
        }
        self.push(screen);
        self.mark(Refresh::Screen);
    }

    /// Opens the book at `path` where it was left, or says why it can't.
    fn open_book(&mut self, path: &str) {
        let same = self.reader.as_ref().is_some_and(|r| r.book().path == path);
        if !same {
            // Another book: close the old one's session first.
            if self.session
                && let Ui { stats: Some(stats), reader: Some(reader), storage, now, .. } = self
            {
                stats.record(StatsEvent::Closed { book: reader.book().path.as_str(), at: *now }, storage);
                self.session = false;
            }
            self.flush();
            match Reader::open(&mut self.storage, path, self.settings) {
                Ok(reader) => self.reader = Some(reader),
                Err(e) => {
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
        if let Screen::Home { .. } = self.screen() {
            self.flush();
            self.load_recent();
        }
    }

    fn home(&mut self) {
        let home = Screen::Home { page: 0 };
        if self.stack != [home] {
            self.stack.clear();
            self.stack.push(home);
            self.arrived();
            self.mark(Refresh::Screen);
        }
    }

    /// Turns the page by `delta`, staying within the screen's pages.
    fn turn(&mut self, delta: i8) {
        let screen = self.screen();
        match screen {
            Screen::Reader => {
                if let Some(reader) = &mut self.reader {
                    match reader.turn(&mut self.storage, delta > 0) {
                        Ok(true) => {
                            if let Some(stats) = &mut self.stats {
                                let event = StatsEvent::PageTurned { book: reader.book().path.as_str(), at: self.now, forward: delta > 0 };
                                stats.record(event, &mut self.storage);
                            }
                            self.mark(Refresh::Screen);
                        }
                        Ok(false) => {}
                        Err(_) => {
                            self.notice = String::from(s::CARD_ERROR);
                            self.open(Screen::Notice);
                        }
                    }
                }
                return;
            }
            Screen::Library { page } => {
                let books = self.library.as_ref().and_then(|l| l.as_ref().ok()).map_or(0, Vec::len);
                let pages = books.div_ceil(LIBRARY_ROWS).max(1) as u16;
                let next = page.saturating_add_signed(i16::from(delta)).min(pages - 1);
                if next != page {
                    *self.stack.last_mut().expect("never empty") = Screen::Library { page: next };
                    self.mark(Refresh::Screen);
                }
                return;
            }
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
            // Page keys over the menu close it and turn the page.
            Screen::ReaderMenu => {
                self.back_to_reader();
                self.mark(Refresh::Partial);
                self.turn(delta);
                return;
            }
            _ => {}
        }
        let page = screen.page().saturating_add_signed(delta).min(screen.pages() - 1);
        if page != screen.page() {
            *self.stack.last_mut().expect("never empty") = screen.with_page(page);
            // A new page is a new screen: pages differ in gray chrome (home's
            // covers and heatmap, the button group's light separators).
            self.mark(Refresh::Screen);
        }
    }

    fn mark(&mut self, refresh: Refresh) {
        self.dirty = Some(self.dirty.map_or(refresh, |d| d.max(refresh)));
    }

    /// Draws the screen if anything changed since the last call, and says
    /// how the panel should show it. `None`: nothing to show.
    pub fn render<D: DrawTarget<Color = Gray4>>(&mut self, target: &mut D) -> Result<Option<Refresh>, D::Error> {
        let Some(refresh) = self.dirty.take() else { return Ok(None) };
        let mut frame = Frame::draw(target);
        screens::build(self.screen(), &self.ctx(), &mut frame);
        frame.finish()?;
        Ok(Some(refresh))
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::Point;

    use super::*;
    use crate::{storage::MemStorage, view::NullTarget};

    type Ui = super::Ui<MemStorage>;

    fn new() -> Ui {
        Ui::new(MemStorage::default())
    }

    fn tap(ui: &mut Ui, x: i32, y: i32) {
        ui.handle(Event::Tap(Point::new(x, y)));
    }

    fn rendered(ui: &mut Ui) -> Option<Refresh> {
        let Ok(r) = ui.render(&mut NullTarget);
        r
    }

    #[test]
    fn starts_on_home_and_draws_once() {
        let mut ui = new();
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn settings_row_opens_settings_and_back_returns() {
        let mut ui = new();
        tap(&mut ui, 150, 1165);
        assert_eq!(ui.screen(), Screen::Settings);
        tap(&mut ui, 40, 90); // the header's back button
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
    }

    #[test]
    fn home_key_goes_home_from_anywhere() {
        let mut ui = new();
        tap(&mut ui, 150, 1165); // Settings
        tap(&mut ui, 300, 2 + 48 + 96 + 120 + 60); // Reader defaults
        assert_eq!(ui.screen(), Screen::ReaderDefaults);
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Home));
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        // Already home: nothing to redraw.
        ui.handle(Event::Key(Key::Home));
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn keys_swipes_and_more_turn_home_pages() {
        let mut ui = new();
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Home { page: 1 });
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.screen(), Screen::Home { page: 1 }, "no page past the last");
        ui.handle(Event::Swipe(Swipe::Down));
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
        tap(&mut ui, 640, 1165); // "..."
        assert_eq!(ui.screen(), Screen::Home { page: 1 });
        tap(&mut ui, 640, 1165); // "<"
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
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
    fn reading() -> Ui {
        use alloc::{format, string::String};
        let mut text = String::new();
        for c in 1..=12 {
            text.push_str(&format!("Chapter {c}\n\n{}\n\n", "Words of the chapter go on for a while here. ".repeat(80)));
        }
        let mut ui = Ui::new(MemStorage::with(&[("/b.txt", text.as_bytes())]));
        ui.open_book("/b.txt");
        assert_eq!(ui.screen(), Screen::Reader);
        rendered(&mut ui);
        ui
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
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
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
        assert_eq!(ui.stack, [Screen::Home { page: 0 }, Screen::Reader]);
        ui.act(Action::Menu(true));
        ui.act(Action::CloseBook);
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
    }

    #[test]
    fn the_stack_stays_bounded_and_keeps_home() {
        let mut ui = new();
        for _ in 0..20 {
            ui.act(Action::Open(Screen::Settings));
        }
        assert_eq!(ui.stack.len(), MAX_DEPTH);
        assert_eq!(ui.stack[0], Screen::Home { page: 0 });
    }

    #[test]
    fn every_screen_draws_and_hit_tests() {
        let screens = [
            Screen::Home { page: 0 },
            Screen::Home { page: 1 },
            Screen::Settings,
            Screen::ReaderDefaults,
            Screen::StatusBar { page: 0 },
            Screen::StatusBar { page: 1 },
            Screen::Reader,
            Screen::ReaderMenu,
            Screen::GoTo { mode: GoMode::Percent, value: 3 },
            Screen::Toc { page: 0 },
            Screen::Library { page: 0 },
            Screen::Notice,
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
        let with_header = [Screen::Settings, Screen::ReaderDefaults, Screen::StatusBar { page: 1 }, Screen::Stub(Stub::About)];
        for screen in with_header {
            let mut ui = new();
            ui.act(Action::Open(screen));
            tap(&mut ui, 40, 90);
            assert_eq!(ui.screen(), Screen::Home { page: 0 }, "{screen:?}");
        }
    }
}
