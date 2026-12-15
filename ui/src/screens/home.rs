//! Home: continue reading, the reading heatmap, the library row, and the last
//! row (`03-home.html`), whose "..." opens Files: File browser and File
//! transfer under a header with a back button (`03-files.html`), and a "<"
//! where "..." was. Before any book is opened, home asks to pick one and
//! has no heatmap (`03-home-no-book.html`). The current book and the library
//! row are real; the heatmap is a placeholder until exercise 3.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};


use super::{Recent, RowState, Shelf, library::button, open, strip};
use crate::{
    cover::Image,
    gfx::{self, INK, Icon, STROKE, TINT, text},
    nav::{Action, Screen, Stub},
    placeholder::{self as sample, Book},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, RADIUS, RADIUS_S, Row},
};

const COVER_L: Size = Size::new(super::COVER_L.0 as u32, super::COVER_L.1 as u32);
const COVER_M: Size = Size::new(super::COVER_M.0 as u32, super::COVER_M.1 as u32);
const WEEKS: usize = 18;
const CELL: u32 = 28;
const CELL_GAP: i32 = 4;

pub fn main<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, shelf: &Shelf) {
    // Only the heatmap is a placeholder, and it shows with a current book.
    strip(frame, shelf.current.is_some());
    match &shelf.current {
        Some(current) => {
            continue_reading(frame, current);
            frame.group(s::READING_WEEKS, Some(open(Screen::Stub(Stub::Stats))));
            heatmap(frame);
        }
        None => pick_a_book(frame),
    }
    frame.group(s::LIBRARY, Some(open(Screen::Library { page: 0 })));
    library_row(frame, shelf);
    frame.homebar(open(Screen::Settings), open(Screen::Files));
}

pub fn files<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    strip(frame, false);
    frame.header(s::FILES, true);
    frame.rows(&[
        Row::link(s::FILE_BROWSER, open(Screen::Stub(Stub::FileBrowser))).sub(s::FILE_BROWSER_SUB).lead(Icon::Folder),
        Row::link(s::FILE_TRANSFER, open(Screen::Stub(Stub::FileTransfer))).sub(s::FILE_TRANSFER_SUB).lead(Icon::Transfer),
    ]);
    // Where home's "..." opened it, a "<" closes it, as the header's does.
    frame.corner_back();
}

/// The current book: big cover, title, progress, and a bar.
fn continue_reading<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, current: &Recent) {
    let area = frame.take(24 + COVER_L.height + 8);
    let top = area.top_left.y + 24;
    let book = Book { title: &current.title, author: "", ..sample::CURRENT };
    let area = Rectangle::new(Point::new(LEFT, top), COVER_L);
    match current.cover.as_deref() {
        Some(image) => real_cover(frame, image, area),
        None => cover(frame, &book, area),
    }

    let left = LEFT + COVER_L.width as i32 + 32;
    let width = CONTENT_WIDTH - COVER_L.width - 32;
    let (small, title) = (&text::REGULAR_26, &text::BOLD_38);
    let mut y = top;
    frame.text(small, s::CONTINUE_READING, Point::new(left, y), width, text::Align::Left, INK);
    y += small.line_height() + 8;
    let title_lh = title.size as i32 * 23 / 20; // line-height 1.15
    for line in title.wrap(book.title, width as i32, 3) {
        let baseline = y + title.baseline_in(title_lh);
        frame.paint(|t| title.draw_line(t, line, Point::new(left, baseline), width, text::Align::Left, INK));
        y += title_lh;
    }

    // Progress and its bar sit at the bottom of the cover.
    let bottom = top + COVER_L.height as i32;
    let line_y = bottom - small.line_height();
    let mut line = text::Buf::<40>::new();
    // Fits: 0 to 100, at most "100%".
    let percent = (current.progress.clamp(0.0, 1.0) * 100.0) as u32;
    line.write_cut(format_args!("{percent}%"));
    frame.text(small, line.as_str(), Point::new(left, line_y), width, text::Align::Left, INK);
    let bar = Rectangle::new(Point::new(left, line_y - 8 - 8), Size::new(width * percent / 100, 8));
    frame.paint(|t| gfx::fill_rounded(t, bar, 2, INK));
    frame.tappable(area, Action::OpenRecent(0));
}

/// Before any book is opened: what goes here and a button to the library,
/// in the space Continue reading and the heatmap take (`.hero-empty`).
fn pick_a_book<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    const HERO_PX: u32 = 560;
    const BUTTON: Size = Size::new(320, 60);
    let area = frame.take(HERO_PX);
    let y = frame.empty_in(area, Icon::Book, s::PICK_A_BOOK, s::PICK_A_BOOK_HINT, 32 + BUTTON.height);
    let at = Point::new(LEFT + (CONTENT_WIDTH - BUTTON.width) as i32 / 2, y + 32);
    button(frame, Rectangle::new(at, BUTTON), s::OPEN_LIBRARY, None, true, open(Screen::Library { page: 0 }));
}

/// The gray a day's reading gets: white for none, darker with more minutes.
fn heat_gray(minutes: u32) -> Gray4 {
    Gray4::new(match minutes {
        0 => 15,
        1..=14 => 12,
        15..=29 => 9,
        30..=59 => 6,
        _ => 3,
    })
}

/// 18 weeks of reading on a light panel, with a legend. Grays are fine:
/// drawn once with home, never changed by a tap.
fn heatmap<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    let legend_font = &text::REGULAR_22;
    let cells_height = 7 * CELL as i32 + 6 * CELL_GAP;
    let height = 20 + cells_height + 14 + legend_font.line_height() + 16;
    let area = frame.take(height as u32);
    let panel = Rectangle::new(Point::new(LEFT, area.top_left.y), Size::new(CONTENT_WIDTH, height as u32));
    frame.tappable(panel, open(Screen::Stub(Stub::Stats)));
    frame.paint(|t| {
        gfx::fill_rounded(t, panel, RADIUS, TINT)?;
        let origin = panel.top_left + Point::new(20, 20);
        let step = CELL as i32 + CELL_GAP;
        for week in 0..WEEKS {
            for day in 0..7 {
                if let Some(minutes) = sample::minutes_read(week, day) {
                    let cell = Rectangle::new(origin + Point::new(week as i32 * step, day as i32 * step), Size::new(CELL, CELL));
                    gfx::fill_rounded(t, cell, 5, heat_gray(minutes))?;
                }
            }
        }
        // Legend, right-aligned: "Less", five swatches, "More".
        let right = panel.top_left.x + panel.size.width as i32 - 20;
        let top = origin.y + cells_height + 14;
        let baseline = top + legend_font.baseline();
        let swatch = 22;
        let more_x = right - legend_font.width(s::MORE_LEGEND);
        let on_panel = text::Paint::on(INK, TINT);
        legend_font.draw(t, s::MORE_LEGEND, Point::new(more_x, baseline), on_panel)?;
        let mut x = more_x - 6 - 5 * (swatch + 6) + 6;
        let swatch_top = top + (legend_font.line_height() - swatch) / 2;
        let less_x = x - 6 - legend_font.width(s::LESS);
        legend_font.draw(t, s::LESS, Point::new(less_x, baseline), on_panel)?;
        for minutes in [0, 10, 20, 45, 90] {
            let r = Rectangle::new(Point::new(x, swatch_top), Size::new(swatch as u32, swatch as u32));
            gfx::fill_rounded(t, r, 4, heat_gray(minutes))?;
            x += swatch + 6;
        }
        Ok(())
    });
}

/// The library row: up to five covers, or four and a "+N more" tile (see
/// `Library::home_row`). Each cover opens its book; the tile, the library.
/// With no books, a line saying how to add some.
fn library_row<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, shelf: &Shelf) {
    let area = frame.take(COVER_M.height);
    let note = match shelf.state {
        RowState::Books => None,
        RowState::NoBooks => Some((s::NO_BOOKS, s::NO_BOOKS_HINT)),
        RowState::OnlyCurrent => Some((s::NO_OTHER_BOOKS, s::NO_OTHER_BOOKS_HINT)),
        RowState::NoCard => Some((s::NO_CARD_TITLE, s::NO_CARD)),
        RowState::CardError => Some((s::SD_CARD, s::CARD_ERROR)),
    };
    if let Some((title, body)) = note {
        row_note(frame, area, title, body);
        return;
    }
    let step = COVER_M.width as i32 + 24;
    let slot = |i: usize| {
        // Fits: at most `ROW_SLOTS` slots.
        Rectangle::new(Point::new(LEFT + i as i32 * step, area.top_left.y), COVER_M)
    };
    // Books without a cover take the sample covers' grays in turn.
    for (i, (book, look)) in shelf.row.iter().zip(sample::RECENT.iter().cycle()).enumerate() {
        let r = slot(i);
        match &book.cover {
            Some(image) => real_cover(frame, image, r),
            None => cover(frame, &Book { title: &book.title, author: "", ..*look }, r),
        }
        // Fits: at most `ROW_SLOTS` books.
        frame.tappable(r, Action::OpenRecent(i as u8 + 1));
    }
    if shelf.more == 0 {
        return;
    }
    let tile = slot(shelf.row.len());
    frame.paint(|t| gfx::outline_rounded(t, tile, RADIUS_S, 2, STROKE, gfx::PAPER));
    let (big, small) = (&text::BOLD_30, &text::REGULAR_22);
    let top = tile.top_left.y + (COVER_M.height as i32 - big.line_height() - small.line_height()) / 2;
    let mut count = text::Buf::<16>::new();
    // Fits: "+" and at most 4 digits (`library::MAX_BOOKS`).
    count.write_cut(format_args!("+{}", shelf.more));
    frame.text(big, count.as_str(), Point::new(tile.top_left.x, top), COVER_M.width, text::Align::Center, INK);
    frame.text(small, s::MORE, Point::new(tile.top_left.x, top + big.line_height()), COVER_M.width, text::Align::Center, INK);
    frame.tappable(tile, open(Screen::Library { page: 0 }));
}

/// Why the row has no books, in its place: a bold line and up to two
/// lines of text. Tapping it opens the library, which says more.
fn row_note<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, title: &str, body: &str) {
    const BODY_LINES: usize = 2;
    let (bold, small) = (&text::BOLD_26, &text::REGULAR_26);
    // Fits: at most `BODY_LINES`.
    let lines = small.wrap(body, CONTENT_WIDTH as i32, BODY_LINES).count() as i32;
    let mut y = area.top_left.y + (COVER_M.height as i32 - bold.line_height() - lines * small.line_height()) / 2;
    frame.text(bold, title, Point::new(LEFT, y), CONTENT_WIDTH, text::Align::Left, INK);
    y += bold.line_height();
    for line in small.wrap(body, CONTENT_WIDTH as i32, BODY_LINES) {
        frame.text(small, line, Point::new(LEFT, y), CONTENT_WIDTH, text::Align::Left, INK);
        y += small.line_height();
    }
    frame.tappable(area, open(Screen::Library { page: 0 }));
}

/// A book's own cover in `area`, with the design's small round corners
/// (`--radius-s`): the corners are painted white over the picture.
pub(super) fn real_cover<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, image: &Image, area: Rectangle) {
    frame.paint(|t| {
        image.draw(t, area.top_left)?;
        let (w, h) = (area.size.width, area.size.height);
        for row in 0..RADIUS_S.min(h / 2) {
            let inset = gfx::corner_inset(RADIUS_S, row);
            for y in [area.top_left.y + row as i32, area.top_left.y + (h - 1 - row) as i32] {
                for x in [area.top_left.x, area.top_left.x + (w - inset) as i32] {
                    t.fill_solid(&Rectangle::new(Point::new(x, y), Size::new(inset, 1)), gfx::PAPER)?;
                }
            }
        }
        Ok(())
    });
}

/// A placeholder cover for a book without one: a gray card with the title
/// near the top and, on big covers, the author at the bottom.
fn cover<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, book: &Book, area: Rectangle) {
    let big = area.size.width > COVER_M.width;
    let (title_font, pad) = if big { (&text::BOLD_30, area.size.width as i32 * 9 / 100) } else { (&text::REGULAR_20, 6) };
    let width = area.size.width - 2 * pad as u32;
    let left = area.top_left.x + pad;
    frame.paint(|t| {
        gfx::outline_rounded(t, area, RADIUS_S, 1, INK, book.cover)?;
        let on_cover = text::Paint::on(book.cover_ink, book.cover);
        let lh = title_font.line_height();
        let mut y = area.top_left.y + pad;
        for line in title_font.wrap(book.title, width as i32, 3) {
            title_font.draw_line(t, line, Point::new(left, y + title_font.baseline_in(lh)), width, text::Align::Center, on_cover)?;
            y += lh;
        }
        if big {
            let author = &text::REGULAR_22;
            let baseline = area.top_left.y + area.size.height as i32 - pad - author.line_height() + author.baseline();
            author.draw_line(t, book.author, Point::new(left, baseline), width, text::Align::Center, on_cover)?;
        }
        Ok(())
    });
}
