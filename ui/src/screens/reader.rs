//! The reader page (`06-reader-page.html`): the book's text in the text
//! area, the status bar above and below it, and tap zones: the left third
//! turns back, the right third forward, the middle opens the menu.


use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Ctx, Page, statusbar::draw_bar};
use crate::{
    SCREEN_SIZE,
    gfx::{
        INK,
        text::{self, Align, Buf},
    },
    nav::Action,
    reader::Reader,
    ruled,
    statusbar::{self, Battery, ReaderState, TextSize},
    view::Frame,
};

/// Status bar text tops and the progress line, from `design/kinda.css`
/// (`.sbar.top`, `.sbar.bottom`, `.sbar-progress`).
const TOP_BAR: i32 = 12;
const BOTTOM_BAR: i32 = 14;
const PROGRESS_BOTTOM: i32 = 4;

pub fn page<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>) {
    page_under(frame, reader, ctx);
    let w = SCREEN_SIZE.width / 3;
    let h = SCREEN_SIZE.height;
    frame.tappable(Rectangle::new(Point::zero(), Size::new(w, h)), Action::PrevPage);
    frame.tappable(Rectangle::new(Point::new((SCREEN_SIZE.width - w) as i32, 0), Size::new(w, h)), Action::NextPage);
    frame.tappable(Rectangle::new(Point::new(w as i32, 0), Size::new(SCREEN_SIZE.width - 2 * w, h)), Action::Menu(true));
}

/// The page as drawn, with no tap zones: under the menu and go to. Ruled
/// Lines (exercise 2) go under the text, once they're written and on.
/// Draws nothing when the page is kept from the last frame.
pub fn page_under<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>) {
    let ruled = ctx.ruled;
    match ctx.page {
        Page::Draw => {}
        Page::Kept => return,
    }
    if ruled::IMPLEMENTED && ruled.on {
        frame.paint(|t| ruled::draw(reader.line_boxes(), ruled, reader.area(), t));
    }
    frame.paint(|t| reader.draw(t));
    status_bar(frame, reader);
}

/// What the status bar engine gets about the page.
pub fn state(reader: &Reader, battery: Option<Battery>) -> ReaderState<'_> {
    let (page, pages) = reader.page_in_chapter();
    ReaderState {
        book_title: &reader.book().title,
        chapter_title: reader.chapter_title().unwrap_or(""),
        page_in_chapter: page as u32 + 1,
        pages_in_chapter: pages as u32,
        page: reader.book().stable_page(reader.position()),
        book_progress: reader.progress(),
        chapter_progress: (page + 1) as f32 / pages as f32,
        // Estimates need reading history (exercise 3); the clock comes
        // with the RTC. Anything here that changes without a `mark` (the
        // clock, the estimates) must join `PageKey` in `nav/prerender.rs`,
        // or a page drawn ahead shows the old value.
        minutes_left_in_chapter: None,
        minutes_left_in_book: None,
        battery,
        time: None,
        date: None,
    }
}

/// The status bar from exercise 1's engine with the default config. Until
/// the engine exists, only the page in the chapter, centered at the bottom.
fn status_bar<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader) {
    let area = reader.area();
    let (left, width) = (area.top_left.x, area.size.width);
    let screen_h = SCREEN_SIZE.height as i32;
    let battery = frame.battery();
    frame.paint(|t| {
        if !statusbar::IMPLEMENTED {
            let font = &text::REGULAR_22;
            let (page, pages) = reader.page_in_chapter();
            let mut label = Buf::<24>::new();
            // Fits: two numbers of at most 6 digits.
            label.write_cut(format_args!("{} / {}", page + 1, pages));
            let baseline = screen_h - BOTTOM_BAR - font.line_height() + font.baseline();
            return font.draw_line(t, label.as_str(), Point::new(left, baseline), width, Align::Center, INK);
        }
        // A config that doesn't parse shows no bar; the settings screen says why.
        let Ok(config) = statusbar::DEFAULT.parse::<statusbar::Config>() else { return Ok(()) };
        let rendered = config.render(&state(reader, battery));
        let font = match rendered.text_size {
            TextSize::Small => &text::REGULAR_20,
            TextSize::Medium => &text::REGULAR_22,
            TextSize::Large => &text::REGULAR_26,
        };
        if let Some(bar) = &rendered.top {
            draw_bar(t, font, bar, rendered.separators, left, width, TOP_BAR)?;
        }
        if let Some(bar) = &rendered.bottom {
            draw_bar(t, font, bar, rendered.separators, left, width, screen_h - BOTTOM_BAR - font.line_height())?;
        }
        if let Some(progress) = rendered.progress {
            let thick = progress.thickness.pixels();
            let w = (width as f32 * progress.fraction.clamp(0.0, 1.0)) as u32;
            let bar = Rectangle::new(Point::new(left, screen_h - PROGRESS_BOTTOM - thick as i32), Size::new(w, thick));
            t.fill_solid(&bar, INK)?;
        }
        Ok(())
    });
}
