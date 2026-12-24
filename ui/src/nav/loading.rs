//! The "Loading" popup on `Ui`: slow work waits as a `Job` until the popup
//! is on the panel, then `Ui::work` runs it.
//!
//! The input that needs slow work only sets the job (`wait_for`) and
//! returns. `render` then draws the popup over the last frame, whatever that
//! shows: the screen under it may not be drawable yet (a book whose layout
//! is from the old font). `deadline` says "now" once the popup is drawn, and
//! the job ends with a whole-screen draw. Input that comes while a job
//! waits is dropped, all but holding POWER.

use alloc::{string::String, vec::Vec};

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use super::{Action, GoMode, Refresh, Screen, Ui};
use crate::{
    Key,
    cover::{self, Fit},
    device::LockSource,
    fonts,
    input::Event,
    reader::{Book, Position, Reader},
    screens,
    storage::Storage,
    strings as s,
    view::Frame,
};

/// Slow work waiting for its popup.
#[derive(Clone, Debug)]
pub(super) enum Job {
    /// Open the book at this path.
    Open(String),
    /// Load this font family.
    Font(fonts::Family),
    /// Lay the open book out again (`Ui::restyle`).
    Restyle,
    /// Turn the page forward or back, into a big chapter.
    Turn { forward: bool },
    /// Jump to the next or previous chapter, a big one.
    Chapter { forward: bool },
    /// Go to's place, in a big chapter.
    GoTo { mode: GoMode, value: u16 },
    /// A contents entry, in a big chapter.
    Toc(u16),
    /// Details of this library book, whose cover isn't cached.
    Details(u16),
}

impl Job {
    /// The line under "Loading".
    const fn note(&self) -> &'static str {
        match self {
            Job::Open(_) => s::OPENING_BOOK,
            Job::Font(_) => s::CHANGING_FONT,
            Job::Restyle => s::UPDATING_LAYOUT,
            Job::Turn { .. } | Job::Chapter { .. } | Job::GoTo { .. } | Job::Toc(_) => s::OPENING_CHAPTER,
            Job::Details(_) => s::PREPARING_COVER,
        }
    }
}

/// A job and whether its popup was drawn: it doesn't run before that.
#[derive(Debug)]
pub(super) struct Waiting {
    job: Job,
    drawn: bool,
}

impl<S: Storage> Ui<S> {
    /// What the "Loading" popup says is going on, while a job waits.
    pub fn loading(&self) -> Option<&'static str> {
        self.waiting.as_ref().map(|w| w.job.note())
    }

    /// Puts the popup up and leaves `job` for `work`.
    pub(super) fn wait_for(&mut self, job: Job) {
        self.waiting = Some(Waiting { job, drawn: false });
        self.mark_same_style(Refresh::Partial);
    }

    /// Whether a job can run now: its popup is drawn, and Kinda isn't about
    /// to sleep (`lock` drops the job).
    pub(super) fn job_due(&self) -> bool {
        !self.sleep_wanted && self.waiting.as_ref().is_some_and(|w| w.drawn)
    }

    /// An input while a job waits: only holding POWER counts. A button's
    /// hold or a press of POWER set to sleep doesn't: the plan drops all but
    /// POWER's hold, and the job is over in a second or two.
    pub(super) fn handle_loading(&mut self, event: Event) {
        if event == Event::KeyHold(Key::Power) {
            self.sleep_wanted = true;
        }
    }

    /// Draws the popup over the last frame, and an overlay (the low battery
    /// dialog) over that. A partial update whatever else changed: that shows
    /// with the job's result.
    pub(super) fn render_loading<D: DrawTarget<Color = Gray4>>(&mut self, target: &mut D, note: &str) -> Result<Refresh, D::Error> {
        self.overlay_only = false;
        self.page_kept = false;
        let mut frame = Frame::over(target);
        screens::loading(&mut frame, note);
        frame.finish()?;
        if let Some(overlay) = self.overlay {
            let mut frame = Frame::over(target).with_battery(self.battery());
            screens::overlay::build(&mut frame, overlay, self.device.light);
            frame.finish()?;
        }
        // Only now: a draw that failed above showed nothing.
        if let Some(waiting) = &mut self.waiting {
            waiting.drawn = true;
        }
        Ok(Refresh::Partial)
    }

    /// Runs the waiting job. The popup goes with the whole screen drawn
    /// again, also when the job failed or changed nothing.
    pub(super) fn run_job(&mut self) {
        let Some(Waiting { job, .. }) = self.waiting.take() else { return };
        match job {
            Job::Open(path) => {
                self.open_book(&path);
                self.make_covers(&path);
            }
            Job::Font(family) => {
                self.pick_font(&family);
                if self.screen() != Screen::Notice {
                    self.act(Action::Back);
                }
            }
            Job::Restyle => self.restyle_book(),
            Job::Turn { forward } => self.turn_page(forward),
            Job::Chapter { forward } => self.jump_chapter(forward),
            Job::GoTo { mode, value } => self.go_to(mode, value),
            Job::Toc(i) => self.go_to_toc(i),
            Job::Details(i) => self.show_details(i),
        }
        self.mark(Refresh::Screen);
        self.sync_session();
        self.wait_for_restyle();
    }

    /// Opens the book at `path`: at once if it's the open one, or if nothing
    /// slow is known to be ahead. On the device a book then opens in 0.1 s
    /// (measured 2026-12-23), and the popup alone takes 0.36 s.
    pub(super) fn ask_book(&mut self, path: String) {
        if self.reader.as_ref().is_some_and(|r| r.book().path == path) {
            return self.open_book(&path);
        }
        // Loading the reader's fonts and decoding a cover take 0.4 to 0.7 s
        // each.
        if self.engine.is_none() || self.covers_missing(&path) {
            return self.wait_for(Job::Open(path));
        }
        match Book::open_if_quick(&mut self.storage, &path, self.settings.book_fonts) {
            Ok(None) => self.wait_for(Job::Open(path)),
            Ok(Some(book)) => self.open_book_from(&path, |_| Ok(book)),
            Err(e) => self.open_book_from(&path, |_| Err(e)),
        }
    }

    /// Uses the family at `i` of the font list: at once if it's the one in
    /// use.
    pub(super) fn ask_font(&mut self, i: u16) {
        let Some(family) = self.families.get(usize::from(i)).cloned() else { return };
        if self.engine().source().name == family.name {
            self.act(Action::Back);
        } else {
            self.wait_for(Job::Font(family));
        }
    }

    /// Shows the details of library book `i`: at once unless its cover must
    /// be decoded first.
    pub(super) fn ask_details(&mut self, i: u16) {
        let (w, h) = screens::COVER_L;
        let decodes = self.library_path(i).is_some_and(|path| cover::needs_decode(&mut self.storage, &path, w, h, Fit::Crop));
        if decodes {
            self.wait_for(Job::Details(i));
        } else {
            self.show_details(i);
        }
    }

    /// Does `job`, a move in the open book, with `now`; first the popup if
    /// `slow` says it enters a big chapter.
    pub(super) fn move_in_book(&mut self, job: Job, slow: impl FnOnce(&Reader) -> bool, now: impl FnOnce(&mut Self)) {
        if self.reader.as_ref().is_some_and(slow) {
            self.wait_for(job);
        } else {
            now(self);
        }
    }

    /// Queues laying the open book out again after a font or size change,
    /// once a screen that shows or uses its pages is on top.
    pub(super) fn wait_for_restyle(&mut self) {
        let shows_book = matches!(self.screen(), Screen::Reader | Screen::ReaderMenu | Screen::GoTo { .. } | Screen::Toc { .. });
        if !self.restyle || !shows_book || self.waiting.is_some() {
            return;
        }
        if self.reader.is_some() && self.engine.is_some() {
            self.wait_for(Job::Restyle);
        } else {
            self.restyle = false;
        }
    }

    /// Lays the open book out with the settings and the font as they are now.
    fn restyle_book(&mut self) {
        self.restyle = false;
        self.fonts_doubtful |= self.card_out;
        if let (Some(reader), Some(engine)) = (&mut self.reader, &self.engine) {
            reader.restyle(&mut self.storage, self.settings, engine.clone());
        }
    }

    /// Makes the covers home and the lock screen will show for `path`, just
    /// opened, while the popup is up: one decode for both, and none once
    /// they're cached.
    fn make_covers(&mut self, path: &str) {
        if self.reader.as_ref().is_none_or(|r| r.book().path != path) {
            return;
        }
        let boxes = self.cover_boxes();
        #[expect(clippy::let_underscore_must_use, reason = "Not fatal: home and the lock screen try again, or do without.")]
        let _ = cover::make(&mut self.storage, path, &boxes);
    }

    /// Whether `make_covers` would have to decode `path`'s cover.
    fn covers_missing(&mut self, path: &str) -> bool {
        self.cover_boxes().into_iter().any(|(w, h, fit)| cover::needs_decode(&mut self.storage, path, w, h, fit))
    }

    /// The sizes the open book's cover shows at: on home, and on the lock
    /// screen if it's set to show the book.
    fn cover_boxes(&self) -> Vec<(u16, u16, Fit)> {
        let (w, h) = screens::COVER_L;
        let power = self.device.power;
        let lock = (power.lock == LockSource::Book).then_some((super::SCREEN_W, super::SCREEN_H, power.cover));
        core::iter::once((w, h, Fit::Crop)).chain(lock).collect()
    }

    /// Opens the details of library book `i`, reading its cover.
    fn show_details(&mut self, i: u16) {
        self.details = self.details_of(i);
        if self.details.is_some() {
            self.push(Screen::Book { book: i });
            self.mark(Refresh::Screen);
        }
    }

    /// Goes to a contents entry or chapter, or a percent, as go to counts
    /// them.
    pub(super) fn go_to(&mut self, mode: GoMode, value: u16) {
        let Some(reader) = &mut self.reader else { return };
        let result = match mode {
            GoMode::Chapter if !reader.book().toc().is_empty() => reader.go_to_toc(&mut self.storage, usize::from(value)),
            GoMode::Chapter => reader.go_to(&mut self.storage, Position { chapter: u32::from(value), offset: 0 }),
            GoMode::Percent => reader.go_to_progress(&mut self.storage, f32::from(value) / 100.0),
        };
        self.after_jump(result);
    }

    /// Goes to entry `i` of the contents.
    pub(super) fn go_to_toc(&mut self, i: u16) {
        let Some(reader) = &mut self.reader else { return };
        let result = reader.go_to_toc(&mut self.storage, usize::from(i));
        self.after_jump(result);
    }
}

/// Whether going to `value` in go to's `mode` enters a big chapter.
pub(super) fn go_to_is_slow(reader: &Reader, mode: GoMode, value: u16) -> bool {
    match mode {
        GoMode::Chapter if !reader.book().toc().is_empty() => reader.toc_is_slow(usize::from(value)),
        GoMode::Chapter => reader.chapter_is_slow(usize::from(value)),
        GoMode::Percent => reader.chapter_is_slow(reader.book().at_progress(f32::from(value) / 100.0).0),
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::Point;

    use super::{super::tests::*, *};
    use crate::{
        controls::Command,
        input::Swipe,
        nav::{Overlay, Stepped, Ui as AnyUi},
        power::Battery,
        reader::engine::FontEngine,
        screens::Lock,
        storage::MemStorage,
    };

    type Ui = AnyUi<MemStorage>;

    /// A short chapter, one of 578 KB, a short one (`big.py`).
    const BIG: &[u8] = include_bytes!("../reader/testdata/big.epub");
    const BIG_FILE: (&str, &[u8]) = ("/big.epub", BIG);

    /// Draws once: the popup, if one waits.
    fn drawn(ui: &mut Ui, target: &mut Pixels) -> Option<Refresh> {
        let Ok(refresh) = ui.render(target);
        refresh
    }

    /// Checks that `ui` waits with `note`: the popup is drawn over `frame`
    /// before the job runs, no input does anything, and nothing is drawn
    /// ahead. `ui` is left with its popup drawn.
    fn assert_waits(ui: &mut Ui, frame: &mut Pixels, note: &str) {
        assert_eq!(ui.loading(), Some(note));
        assert!(ui.modal());
        assert_ne!(ui.deadline(), Some(ui.clock_ms), "not before the popup is drawn");
        assert!(!ui.work(), "not before the popup is drawn");
        assert_eq!(ui.loading(), Some(note));
        let before = frame.0.clone();
        assert_eq!(drawn(ui, frame), Some(Refresh::Partial));
        assert!(before != frame.0, "the popup shows");
        assert_eq!(ui.deadline(), Some(ui.clock_ms), "now it runs");
        let (stack, page) = (ui.stack.clone(), ui.reader().map(Reader::position));
        let center = Point::new(342, 600);
        let keys = Key::ALL.into_iter().flat_map(|k| [Event::Key(k), Event::KeyHold(k)]).filter(|&e| e != Event::KeyHold(Key::Power));
        let touches = [Event::Tap(center), Event::LongPress(center), Event::LongPressEnd, Event::Swipe(Swipe::Left), Event::PullDown, Event::PullUp];
        for event in keys.chain(touches) {
            ui.handle(event);
            assert_eq!((&ui.stack, ui.reader().map(Reader::position), ui.overlay(), ui.loading()), (&stack, page, None, Some(note)), "{event:?}");
            assert!(!ui.wants_sleep(), "{event:?}");
        }
        let mut spare = Pixels::new();
        let Ok(ahead) = ui.prerender(&mut spare);
        assert!(!ahead);
        assert_eq!(ui.take_prerendered(), None);
    }

    /// Runs the job and draws its result, which must be what a whole draw
    /// gives: nothing of the popup is left.
    fn finish(ui: &mut Ui, frame: &mut Pixels) {
        assert!(ui.work());
        assert_eq!((ui.loading(), ui.modal()), (None, false));
        assert_eq!(ui.take_prerendered(), None);
        assert_eq!(drawn(ui, frame), Some(Refresh::Screen));
        assert!(frame.0 == full_frame(ui).0);
    }

    fn frame_of(ui: &mut Ui) -> Pixels {
        let mut frame = Pixels::new();
        rendered(ui);
        ui.mark(Refresh::Screen);
        drawn(ui, &mut frame);
        frame
    }

    fn index_of(ui: &Ui, path: &str) -> u16 {
        library(ui).find(path).and_then(|i| u16::try_from(i).ok()).expect("on the card")
    }

    #[test]
    fn a_book_opens_behind_the_popup_as_it_does_directly() {
        let mut ui = with_library();
        let mut frame = frame_of(&mut ui);
        let i = index_of(&ui, "/Novels/a.epub");
        ui.act(Action::OpenBook(i));
        assert!(ui.reader().is_none());
        assert_waits(&mut ui, &mut frame, s::OPENING_BOOK);
        finish(&mut ui, &mut frame);
        assert_eq!(ui.screen(), Screen::Reader);
        let mut direct = with_library();
        direct.open_book("/Novels/a.epub");
        assert!(frame.0 == full_frame(&direct).0);
        assert!(ui.session, "the reading session is open");
        // The open book again, from home: no popup.
        ui.handle(Event::Key(Key::Home));
        ui.act(Action::OpenRecent(0));
        assert_eq!((ui.screen(), ui.loading()), (Screen::Reader, None));
    }

    #[test]
    fn a_book_that_opens_fast_shows_no_popup() {
        let mut ui = with_library();
        let (epub, txt) = (index_of(&ui, "/Novels/a.epub"), index_of(&ui, "/c.txt"));
        // The fonts load with the first book, so even a small one waits.
        ui.act(Action::OpenBook(txt));
        assert_eq!(ui.loading(), Some(s::OPENING_BOOK));
        rendered(&mut ui);
        // Its covers must be made the first time.
        ui.act(Action::OpenBook(epub));
        assert_eq!(ui.loading(), Some(s::OPENING_BOOK));
        rendered(&mut ui);
        // Then neither waits, and the page is what a direct open draws.
        for (i, path) in [(txt, "/c.txt"), (epub, "/Novels/a.epub")] {
            ui.act(Action::OpenBook(i));
            assert_eq!((ui.loading(), ui.screen()), (None, Screen::Reader));
            assert_eq!(ui.reader().map(|r| r.book().path.as_str()), Some(path));
            assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        }
        let mut direct = with_library();
        direct.open_book("/Novels/a.epub");
        assert!(full_frame(&ui).0 == full_frame(&direct).0);
        // A new lock cover to make: it waits.
        ui.act(Action::OpenBook(txt));
        ui.device.power.cover = if ui.device.power.cover == Fit::Crop { Fit::Fit } else { Fit::Crop };
        ui.act(Action::OpenBook(epub));
        assert_eq!(ui.loading(), Some(s::OPENING_BOOK));
    }

    #[test]
    fn small_book_fonts_do_not_bring_the_popup() {
        let fonts: &[u8] = include_bytes!("../reader/testdata/fonts.epub");
        let mut ui = reading_with(&[("/f.epub", fonts)]);
        ui.settings.book_fonts = true;
        ui.open_book("/f.epub");
        ui.make_covers("/f.epub");
        ui.open_book("/b.txt");
        ui.ask_book(String::from("/f.epub"));
        assert_eq!(ui.loading(), None);
        assert!(ui.reader().is_some_and(|r| r.font_bytes() > 0), "opened in its own fonts");
    }

    #[test]
    fn a_missing_book_says_so_at_once_when_the_fonts_are_loaded() {
        for path in ["/c.txt", "/Classics/b.epub"] {
            let mut ui = with_library();
            let i = index_of(&ui, path);
            ui.open_book("/Novels/a.epub");
            ui.storage.files.remove(path);
            ui.act(Action::OpenBook(i));
            assert_eq!((ui.loading(), ui.screen(), ui.notice.as_str()), (None, Screen::Notice, s::BOOK_MISSING), "{path}");
            assert_eq!(ui.reader().map(|r| r.book().path.as_str()), Some("/Novels/a.epub"), "the open book stays");
        }
    }

    #[test]
    fn a_fast_open_saves_the_old_book_and_moves_the_session() {
        let mut ui = reading_with(&[("/c.txt", b"Chapter 1\n\nOther words.")]);
        ui.sync_session();
        for _ in 0..2 {
            ui.handle(Event::Key(Key::Next));
            rendered(&mut ui);
        }
        let place = ui.reader().map(Reader::position).expect("open");
        // From the library, over the reader: the old book is still open.
        ui.act(Action::Menu(true));
        ui.act(Action::Open(Screen::Library { page: 0 }));
        rendered(&mut ui);
        while ui.work() {}
        rendered(&mut ui);
        let i = index_of(&ui, "/c.txt");
        let row = ui.library_page.books.iter().position(|b| b.book == i).and_then(|r| i32::try_from(r).ok()).expect("shown");
        ui.handle(Event::Tap(Point::new(300, 2 + 48 + 96 + 96 + row * 108 + 54)));
        assert_eq!((ui.loading(), ui.screen()), (None, Screen::Reader));
        assert_eq!(ui.reader().map(|r| r.book().path.as_str()), Some("/c.txt"));
        let saved = crate::reader::progress::load(&mut ui.storage, "/b.txt").expect("saved");
        assert_eq!((saved.chapter, saved.offset), (place.chapter, place.offset));
        assert!(ui.session, "the new book's session is open");
        // Its turns were counted, and closing /c.txt's session leaves them.
        ui.handle(Event::Key(Key::Home));
        assert!(!ui.session);
        let pages = |path: &str| ui.stats.as_ref().and_then(|s| s.books().into_iter().find(|b| b.path == path)).map_or(0, |b| b.pages);
        assert_eq!((pages("/b.txt"), pages("/c.txt")), (2, 0));
    }

    #[test]
    fn a_book_left_in_a_big_chapter_and_a_big_text_open_behind_the_popup() {
        let text = "Words of a long text.\n\n".repeat(30_000);
        let mut ui = reading_with(&[BIG_FILE, ("/long.txt", text.as_bytes())]);
        let slow = |ui: &mut Ui, path: &str| {
            ui.ask_book(String::from(path));
            let slow = ui.loading().is_some();
            rendered(ui);
            assert_eq!(ui.reader().map(|r| r.book().path.as_str()), Some(path));
            slow
        };
        // Once for the covers it hasn't got (that is cached too).
        ui.open_book("/big.epub");
        ui.make_covers("/big.epub");
        assert!(!slow(&mut ui, "/b.txt"));
        assert!(slow(&mut ui, "/big.epub"), "no saved place: it may open in the big one");
        ui.act(Action::TocEntry(2));
        assert!(!slow(&mut ui, "/b.txt"));
        assert!(!slow(&mut ui, "/big.epub"), "left in its short last chapter");
        ui.act(Action::TocEntry(1));
        rendered(&mut ui);
        assert!(!slow(&mut ui, "/b.txt"));
        assert!(slow(&mut ui, "/big.epub"), "left in its big one");
        assert!(slow(&mut ui, "/long.txt"));
        // A cover page, then the big chapter, and left there without a turn:
        // no place is saved.
        ui.storage.files.insert(String::from("/big-cover.epub"), include_bytes!("../reader/testdata/big-cover.epub").to_vec());
        ui.open_book("/big-cover.epub");
        ui.make_covers("/big-cover.epub");
        assert_eq!(ui.reader().map(|r| r.position().chapter), Some(1), "past the cover page");
        assert!(!slow(&mut ui, "/b.txt"));
        assert!(crate::reader::progress::load(&mut ui.storage, "/big-cover.epub").is_none());
        assert!(slow(&mut ui, "/big-cover.epub"));
    }

    #[test]
    fn a_book_that_does_not_open_says_so_and_the_popup_goes() {
        let mut ui = with_library();
        let mut frame = frame_of(&mut ui);
        let i = index_of(&ui, "/Novels/a.epub");
        ui.storage.files.remove("/Novels/a.epub");
        ui.act(Action::OpenBook(i));
        assert_waits(&mut ui, &mut frame, s::OPENING_BOOK);
        finish(&mut ui, &mut frame);
        assert_eq!((ui.screen(), ui.notice.as_str()), (Screen::Notice, s::BOOK_MISSING));
    }

    #[test]
    fn opening_a_book_makes_the_covers_home_and_the_lock_screen_show() {
        let (w, h) = screens::COVER_L;
        let cached = |ui: &mut Ui, w, h, fit| matches!(cover::cached(&mut ui.storage, "/a.epub", w, h, fit), Ok(Some(_)));
        for source in [LockSource::Book, LockSource::Art] {
            let mut ui = Ui::new(MemStorage::with(&[("/a.epub", COVERED)]));
            ui.device.power.lock = source;
            ui.act(Action::OpenRecent(1));
            rendered(&mut ui);
            assert_eq!(ui.screen(), Screen::Reader);
            assert!(cached(&mut ui, w, h, Fit::Crop));
            let fit = ui.device.power.cover;
            assert_eq!(cached(&mut ui, super::super::SCREEN_W, super::super::SCREEN_H, fit), source == LockSource::Book);
        }
    }

    #[test]
    fn a_font_loads_behind_the_popup() {
        let mut ui = reading_with(&[("/.kinda/fonts/I.ttf", INTER)]);
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        let mut frame = frame_of(&mut ui);
        let at = |ui: &Ui, name: &str| ui.families.iter().position(|f| f.name == name).and_then(|i| u16::try_from(i).ok()).expect("listed");
        ui.act(Action::PickFont(at(&ui, "Inter")));
        assert_waits(&mut ui, &mut frame, s::CHANGING_FONT);
        finish(&mut ui, &mut frame);
        assert_eq!((ui.screen(), ui.engine().family()), (Screen::typography(0), "Inter"));
        // The font in use: straight back.
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        ui.act(Action::PickFont(at(&ui, "Inter")));
        assert_eq!((ui.screen(), ui.loading()), (Screen::typography(0), None));
        rendered(&mut ui);
        // Back to the page: laid out in the new font.
        ui.handle(Event::Tap(Point::new(40, 90)));
        assert_waits(&mut ui, &mut frame, s::UPDATING_LAYOUT);
        assert_eq!(ui.reader().map(Reader::family), Some(fonts::BUILTIN));
        finish(&mut ui, &mut frame);
        assert_eq!((ui.screen(), ui.reader().map(Reader::family)), (Screen::Reader, Some("Inter")));
    }

    #[test]
    fn a_font_that_does_not_load_says_so() {
        let mut ui = reading_with(&[("/.kinda/fonts/I.ttf", INTER)]);
        ui.act(Action::Open(Screen::Fonts { page: 0 }));
        let mut frame = frame_of(&mut ui);
        let i = ui.families.iter().position(|f| f.name == "Inter").and_then(|i| u16::try_from(i).ok()).expect("listed");
        ui.storage.files.remove("/.kinda/fonts/I.ttf");
        ui.act(Action::PickFont(i));
        assert_waits(&mut ui, &mut frame, s::CHANGING_FONT);
        finish(&mut ui, &mut frame);
        assert_eq!((ui.screen(), ui.notice_title), (Screen::Notice, s::CANT_LOAD_FONT));
        assert_eq!(ui.engine().family(), fonts::BUILTIN);
    }

    #[test]
    fn a_new_size_lays_the_book_out_behind_the_popup() {
        let mut ui = reading();
        tap(&mut ui, 342, 600); // menu
        ui.act(Action::Open(Screen::typography(0)));
        ui.act(Action::Step(Stepped::Size, 8));
        assert_eq!(ui.loading(), None, "not while stepping");
        let mut frame = frame_of(&mut ui);
        ui.handle(Event::Tap(Point::new(40, 90)));
        assert_waits(&mut ui, &mut frame, s::UPDATING_LAYOUT);
        finish(&mut ui, &mut frame);
        assert_eq!(ui.screen(), Screen::Reader);
        // The same as a direct restyle of the same book.
        let mut direct = reading();
        let settings = ui.settings;
        let engine = alloc::rc::Rc::new(FontEngine::builtin());
        let AnyUi { reader: Some(reader), storage, .. } = &mut direct else { panic!("open") };
        reader.restyle(storage, settings, engine);
        let boxes = |r: &Reader| r.line_boxes().collect::<Vec<_>>();
        assert_eq!(ui.reader().map(boxes), direct.reader().map(boxes));
        assert_eq!(ui.reader().map(Reader::page_in_chapter), direct.reader().map(Reader::page_in_chapter));
    }

    #[test]
    fn every_way_into_a_big_chapter_shows_the_popup() {
        type Way = (&'static str, fn(&mut Ui));
        let ways: [Way; 5] = [
            ("turn", |ui| ui.handle(Event::Key(Key::Next))),
            ("next chapter", |ui| ui.run(crate::controls::Command::NextChapter)),
            ("contents", |ui| ui.act(Action::TocEntry(1))),
            ("go to chapter", |ui| {
                ui.act(Action::Open(Screen::GoTo { mode: GoMode::Chapter, value: 0 }));
                ui.act(Action::GoStep(1));
                ui.act(Action::GoConfirm);
            }),
            ("go to percent", |ui| {
                ui.act(Action::Open(Screen::GoTo { mode: GoMode::Percent, value: 0 }));
                ui.act(Action::GoStep(40));
                ui.act(Action::GoConfirm);
            }),
        ];
        for (name, way) in ways {
            let mut ui = reading_with(&[BIG_FILE]);
            ui.open_book("/big.epub");
            assert_eq!(ui.reader().map(Reader::page_in_chapter), Some((0, 1)), "{name}");
            let mut frame = frame_of(&mut ui);
            way(&mut ui);
            assert_waits(&mut ui, &mut frame, s::OPENING_CHAPTER);
            finish(&mut ui, &mut frame);
            assert_eq!((ui.screen(), ui.reader().map(|r| r.position().chapter)), (Screen::Reader, Some(1)), "{name}");
            // Inside it, and out of it into a short one: no popup.
            ui.handle(Event::Key(Key::Next));
            assert_eq!(ui.loading(), None, "{name}");
            ui.act(Action::TocEntry(2));
            assert_eq!((ui.loading(), ui.reader().map(|r| r.position().chapter)), (None, Some(2)), "{name}");
            // And back into it, on its last page.
            rendered(&mut ui);
            ui.handle(Event::Key(Key::Prev));
            assert_eq!(ui.loading(), Some(s::OPENING_CHAPTER), "{name}");
        }
    }

    #[test]
    fn a_big_chapter_the_card_cannot_give_leaves_the_page_and_says_so() {
        let mut ui = reading_with(&[BIG_FILE]);
        ui.open_book("/big.epub");
        let mut frame = frame_of(&mut ui);
        ui.storage.files.remove("/big.epub");
        ui.handle(Event::Key(Key::Next));
        assert_waits(&mut ui, &mut frame, s::OPENING_CHAPTER);
        finish(&mut ui, &mut frame);
        assert_eq!((ui.screen(), ui.notice.as_str()), (Screen::Notice, s::CARD_ERROR));
        assert_eq!(ui.reader().map(|r| r.position().chapter), Some(0));
    }

    /// A target whose every draw fails.
    struct Broken;

    impl OriginDimensions for Broken {
        fn size(&self) -> Size {
            crate::SCREEN_SIZE
        }
    }

    impl DrawTarget for Broken {
        type Color = Gray4;
        type Error = ();

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, _: I) -> Result<(), ()> {
            Err(())
        }
    }

    #[test]
    fn a_popup_that_fails_to_draw_is_drawn_again() {
        let mut ui = with_library();
        let mut frame = frame_of(&mut ui);
        let i = index_of(&ui, "/Novels/a.epub");
        ui.act(Action::OpenBook(i));
        assert_eq!(ui.render(&mut Broken), Err(()));
        assert_waits(&mut ui, &mut frame, s::OPENING_BOOK);
        finish(&mut ui, &mut frame);
        assert_eq!(ui.screen(), Screen::Reader);
    }

    #[test]
    fn a_turn_into_a_big_chapter_counts_as_a_turn() {
        let mut ui = reading_with(&[BIG_FILE]);
        ui.open_book("/big.epub");
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Next));
        assert!(ui.turns.is_empty());
        rendered(&mut ui);
        assert_eq!(ui.turns, [(None, true)]);
    }

    #[test]
    fn details_wait_only_for_a_cover_that_is_not_cached() {
        let mut ui = with_library();
        let mut frame = frame_of(&mut ui);
        let i = index_of(&ui, "/Novels/a.epub");
        ui.act(Action::Details(i));
        assert_waits(&mut ui, &mut frame, s::PREPARING_COVER);
        finish(&mut ui, &mut frame);
        assert_eq!(ui.screen(), Screen::Book { book: i });
        assert!(ui.details.as_ref().is_some_and(|d| d.cover.is_some()));
        // Cached now; and a text book never has one.
        let txt = index_of(&ui, "/c.txt");
        for i in [i, txt] {
            ui.act(Action::Back);
            rendered(&mut ui);
            ui.act(Action::Details(i));
            assert_eq!((ui.screen(), ui.loading()), (Screen::Book { book: i }, None));
        }
    }

    #[test]
    fn a_power_press_set_to_sleep_does_nothing_over_the_popup() {
        let mut ui = with_library();
        let mut frame = frame_of(&mut ui);
        ui.device.controls.power_press = Command::Sleep;
        let i = index_of(&ui, "/Novels/a.epub");
        ui.act(Action::OpenBook(i));
        let note = ui.loading();
        assert!(note.is_some());
        // Before the popup is drawn, and after.
        for _ in 0..2 {
            ui.handle(Event::Key(Key::Power));
            assert_eq!((ui.loading(), ui.wants_sleep()), (note, false));
            drawn(&mut ui, &mut frame);
        }
        assert!(ui.work(), "the job still runs");
        assert_eq!(ui.screen(), Screen::Reader);
    }

    #[test]
    fn holding_power_sleeps_over_the_popup_and_drops_the_job() {
        // Before the popup is drawn, and after.
        for draw in [false, true] {
            let mut ui = with_library();
            let mut frame = frame_of(&mut ui);
            let i = index_of(&ui, "/Novels/a.epub");
            ui.act(Action::OpenBook(i));
            if draw {
                drawn(&mut ui, &mut frame);
            }
            ui.handle(Event::KeyHold(Key::Power));
            assert!(ui.wants_sleep());
            assert!(!ui.work(), "no work before sleep");
            ui.lock();
            assert_eq!((ui.screen(), ui.loading()), (Screen::Lock, None));
            assert_eq!(ui.lock, Some(Lock::Art));
            assert_eq!(drawn(&mut ui, &mut frame), Some(Refresh::Screen));
            assert!(frame.0 == full_frame(&ui).0);
            // The power stayed on: back in the library, nothing opens.
            ui.handle(Event::Key(Key::Next));
            assert_eq!((ui.screen(), ui.loading()), (Screen::Library { page: 0 }, None));
        }
    }

    #[test]
    fn the_low_battery_dialog_shows_over_the_popup_and_stays_after_it() {
        let mut ui = reading_with(&[BIG_FILE]);
        ui.set_battery(Some(Battery { percent: 50, charging: false }));
        ui.open_book("/big.epub");
        let mut frame = frame_of(&mut ui);
        ui.handle(Event::Key(Key::Next));
        drawn(&mut ui, &mut frame);
        let popup = frame.0.clone();
        ui.set_battery(Some(Battery { percent: 5, charging: false }));
        assert_eq!(ui.overlay(), Some(Overlay::LowBattery(5)));
        assert_eq!(drawn(&mut ui, &mut frame), Some(Refresh::Partial));
        assert!(popup != frame.0);
        assert!(ui.work());
        assert_eq!(drawn(&mut ui, &mut frame), Some(Refresh::Screen));
        assert_eq!((ui.overlay(), ui.reader().map(|r| r.position().chapter)), (Some(Overlay::LowBattery(5)), Some(1)));
        // Its OK leaves the page as a whole draw gives it.
        ui.handle(Event::Key(Key::Boot));
        assert_eq!(drawn(&mut ui, &mut frame), Some(Refresh::Partial));
        assert!(frame.0 == full_frame(&ui).0);
    }

    #[test]
    fn a_page_drawn_ahead_does_not_outlive_a_job() {
        let mut ui = reading();
        let mut spare = Pixels::new();
        let Ok(true) = ui.prerender(&mut spare) else { panic!("drawn ahead") };
        ui.act(Action::SetJustify(false));
        rendered(&mut ui);
        ui.handle(Event::Key(Key::Next));
        assert_eq!(ui.take_prerendered(), None);
    }
}
