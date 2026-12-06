//! Screens and navigation: a stack of screens, what each input does to it,
//! and which kind of refresh the change needs.
//!
//! Rules from the design spec: HOME goes home from anywhere, every screen
//! works by touch alone, lists are paged (PREV, NEXT, the volume keys and
//! swipes turn pages), and taps change only black and white pixels.

use alloc::vec::Vec;

use embedded_graphics::{pixelcolor::Gray4, prelude::*};

use crate::{
    Key,
    input::{Event, Swipe},
    screens,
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
    /// A screen that a later milestone builds.
    Stub(Stub),
}

/// Screens not built in M1. Each shows what's coming and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stub {
    Reader,
    Library,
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
}

/// How the panel should show a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refresh {
    /// The same screen with black-and-white changes: a fast update of the
    /// changed pixels. No M1 screen changes in place yet; toggles and
    /// selections in M2 will.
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

/// The whole UI: the screen stack and what still needs drawing.
pub struct Ui {
    /// Never empty; the bottom is always home.
    stack: Vec<Screen>,
    dirty: Option<Refresh>,
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    /// Starts on home, with the whole screen to draw.
    pub fn new() -> Self {
        let mut stack = Vec::with_capacity(MAX_DEPTH);
        stack.push(Screen::Home { page: 0 });
        Self { stack, dirty: Some(Refresh::Screen) }
    }

    /// The screen on top.
    pub fn screen(&self) -> Screen {
        *self.stack.last().expect("the stack always holds home")
    }

    /// Acts on one input event.
    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Key(Key::Home) => self.home(),
            Event::Key(Key::Prev | Key::VolumeUp) | Event::Swipe(Swipe::Right | Swipe::Down) => self.turn(-1),
            Event::Key(Key::Next | Key::VolumeDown) | Event::Swipe(Swipe::Left | Swipe::Up) => self.turn(1),
            Event::Tap(point) => {
                let mut frame = Frame::hit_test(point);
                screens::build(self.screen(), &mut frame);
                if let Some(action) = frame.hit() {
                    self.act(action);
                }
            }
            // POWER is the firmware's (sleep, power-off). BOOT confirms, and no
            // M1 screen has anything to confirm. Holds and long presses are
            // kept for later shortcuts (hold HOME: frontlight pull-down).
            Event::Key(Key::Power | Key::Boot) | Event::KeyHold(_) | Event::LongPress(_) => {}
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Open(screen) => {
                if self.stack.len() == MAX_DEPTH {
                    self.stack.remove(1);
                }
                self.stack.push(screen);
                self.mark(Refresh::Screen);
            }
            Action::Back => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                    self.mark(Refresh::Screen);
                }
            }
            Action::PrevPage => self.turn(-1),
            Action::NextPage => self.turn(1),
        }
    }

    fn home(&mut self) {
        let home = Screen::Home { page: 0 };
        if self.stack != [home] {
            self.stack.clear();
            self.stack.push(home);
            self.mark(Refresh::Screen);
        }
    }

    /// Turns the page by `delta`, staying within the screen's pages.
    fn turn(&mut self, delta: i8) {
        let screen = self.screen();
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
        screens::build(self.screen(), &mut frame);
        frame.finish()?;
        Ok(Some(refresh))
    }
}

#[cfg(test)]
mod tests {
    use embedded_graphics::prelude::Point;

    use super::*;
    use crate::view::NullTarget;

    fn tap(ui: &mut Ui, x: i32, y: i32) {
        ui.handle(Event::Tap(Point::new(x, y)));
    }

    fn rendered(ui: &mut Ui) -> Option<Refresh> {
        let Ok(r) = ui.render(&mut NullTarget);
        r
    }

    #[test]
    fn starts_on_home_and_draws_once() {
        let mut ui = Ui::new();
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
        assert_eq!(rendered(&mut ui), None);
    }

    #[test]
    fn settings_row_opens_settings_and_back_returns() {
        let mut ui = Ui::new();
        tap(&mut ui, 150, 1165);
        assert_eq!(ui.screen(), Screen::Settings);
        tap(&mut ui, 40, 90); // the header's back button
        assert_eq!(ui.screen(), Screen::Home { page: 0 });
    }

    #[test]
    fn home_key_goes_home_from_anywhere() {
        let mut ui = Ui::new();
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
        let mut ui = Ui::new();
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
        let mut ui = Ui::new();
        ui.act(Action::Open(Screen::StatusBar { page: 0 }));
        rendered(&mut ui);
        ui.handle(Event::Key(Key::VolumeDown));
        assert_eq!(ui.screen(), Screen::StatusBar { page: 1 });
        assert_eq!(rendered(&mut ui), Some(Refresh::Screen));
    }

    #[test]
    fn the_stack_stays_bounded_and_keeps_home() {
        let mut ui = Ui::new();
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
            Screen::Stub(Stub::Reader),
        ];
        for screen in screens {
            let mut ui = Ui::new();
            ui.act(Action::Open(screen));
            assert!(rendered(&mut ui).is_some());
            for y in (0..1216).step_by(50) {
                tap(&mut ui, 300, y);
            }
        }
        // Every screen with a header goes back with its back button.
        let with_header = [Screen::Settings, Screen::ReaderDefaults, Screen::StatusBar { page: 1 }, Screen::Stub(Stub::About)];
        for screen in with_header {
            let mut ui = Ui::new();
            ui.act(Action::Open(screen));
            tap(&mut ui, 40, 90);
            assert_eq!(ui.screen(), Screen::Home { page: 0 }, "{screen:?}");
        }
    }
}
