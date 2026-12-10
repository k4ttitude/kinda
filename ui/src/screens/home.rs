//! Home: continue reading, the reading heatmap, recent books, and the last
//! row (`03-home.html`), whose "..." opens Files: File browser and File
//! transfer under a header with a back button (`03-files.html`). The current
//! and recent books are real once a book has been opened; covers, the heatmap
//! and the book count are placeholders until M4 and exercise 3.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};


use super::{Recent, open, strip};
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

pub fn main<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: &[Recent]) {
    strip(frame, true);
    continue_reading(frame, books.first());
    frame.group(s::READING_WEEKS, Some(open(Screen::Stub(Stub::Stats))));
    heatmap(frame);
    frame.group(s::LIBRARY, Some(open(Screen::Library { page: 0 })));
    recent(frame, books.get(1..).unwrap_or(&[]));
    frame.homebar(open(Screen::Settings), open(Screen::Files));
}

pub fn files<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>) {
    strip(frame, false);
    frame.header(s::FILES, true);
    frame.rows(&[
        Row::link(s::FILE_BROWSER, open(Screen::Stub(Stub::FileBrowser))).sub(s::FILE_BROWSER_SUB).lead(Icon::Folder),
        Row::link(s::FILE_TRANSFER, open(Screen::Stub(Stub::FileTransfer))).sub(s::FILE_TRANSFER_SUB).lead(Icon::Transfer),
    ]);
}

/// The current book: big cover, title, author, chapter and progress. Sample
/// data until a book has been opened.
fn continue_reading<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, current: Option<&Recent>) {
    let area = frame.take(24 + COVER_L.height + 8);
    let top = area.top_left.y + 24;
    let real = current.map(|r| Book { title: &r.title, author: "", ..sample::CURRENT });
    let book = real.as_ref().unwrap_or(&sample::CURRENT);
    let area = Rectangle::new(Point::new(LEFT, top), COVER_L);
    match current.and_then(|r| r.cover.as_deref()) {
        Some(image) => real_cover(frame, image, area),
        None => cover(frame, book, area),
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
    frame.text(small, book.author, Point::new(left, y + 8), width, text::Align::Left, INK);

    // Chapter, progress bar and time left sit at the bottom of the cover.
    let bottom = top + COVER_L.height as i32;
    let line_y = bottom - small.line_height();
    let mut line = text::Buf::<40>::new();
    let percent = match current {
        Some(r) => {
            let p = (r.progress * 100.0) as u32;
            // Fits: at most "100%".
            line.write_cut(format_args!("{p}%"));
            p
        }
        None => {
            line.write_cut(format_args!("{}", sample::PROGRESS_LINE));
            sample::PROGRESS_PERCENT
        }
    };
    frame.text(small, line.as_str(), Point::new(left, line_y), width, text::Align::Left, INK);
    let bar = Rectangle::new(Point::new(left, line_y - 8 - 8), Size::new(width * percent.min(100) / 100, 8));
    frame.paint(|t| gfx::fill_rounded(t, bar, 2, INK));
    if current.is_none() {
        frame.text(small, sample::CHAPTER, Point::new(left, bar.top_left.y - 8 - small.line_height()), width, text::Align::Left, INK);
    }
    frame.tappable(area, Action::OpenRecent(0));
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
        legend_font.draw(t, s::MORE_LEGEND, Point::new(more_x, baseline), INK)?;
        let mut x = more_x - 6 - 5 * (swatch + 6) + 6;
        let swatch_top = top + (legend_font.line_height() - swatch) / 2;
        let less_x = x - 6 - legend_font.width(s::LESS);
        legend_font.draw(t, s::LESS, Point::new(less_x, baseline), INK)?;
        for minutes in [0, 10, 20, 45, 90] {
            let r = Rectangle::new(Point::new(x, swatch_top), Size::new(swatch as u32, swatch as u32));
            gfx::fill_rounded(t, r, 4, heat_gray(minutes))?;
            x += swatch + 6;
        }
        Ok(())
    });
}

/// Four recent covers and a "+210 more" tile. Sample covers until books
/// have been opened; each opens its book, or the library.
fn recent<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: &[Recent]) {
    let area = frame.take(COVER_M.height);
    let step = COVER_M.width as i32 + 24;
    for (i, sample_book) in sample::RECENT.iter().enumerate() {
        let r = Rectangle::new(Point::new(LEFT + i as i32 * step, area.top_left.y), COVER_M);
        match books.get(i) {
            Some(Recent { cover: Some(image), .. }) => real_cover(frame, image, r),
            Some(b) => cover(frame, &Book { title: &b.title, author: "", ..sample::RECENT[i] }, r),
            None if books.is_empty() => cover(frame, sample_book, r),
            None => continue,
        }
        frame.tappable(r, Action::OpenRecent(i as u8 + 1));
    }
    let tile = Rectangle::new(Point::new(LEFT + 4 * step, area.top_left.y), COVER_M);
    frame.paint(|t| gfx::outline_rounded(t, tile, RADIUS_S, 2, STROKE, gfx::PAPER));
    let (big, small) = (&text::BOLD_30, &text::REGULAR_22);
    let top = tile.top_left.y + (COVER_M.height as i32 - big.line_height() - small.line_height()) / 2;
    frame.text(big, sample::MORE_BOOKS, Point::new(tile.top_left.x, top), COVER_M.width, text::Align::Center, INK);
    frame.text(small, s::MORE, Point::new(tile.top_left.x, top + big.line_height()), COVER_M.width, text::Align::Center, INK);
    frame.tappable(tile, open(Screen::Library { page: 0 }));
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
        let lh = title_font.line_height();
        let mut y = area.top_left.y + pad;
        for line in title_font.wrap(book.title, width as i32, 3) {
            title_font.draw_line(t, line, Point::new(left, y + title_font.baseline_in(lh)), width, text::Align::Center, book.cover_ink)?;
            y += lh;
        }
        if big {
            let author = &text::REGULAR_22;
            let baseline = area.top_left.y + area.size.height as i32 - pad - author.line_height() + author.baseline();
            author.draw_line(t, book.author, Point::new(left, baseline), width, text::Align::Center, book.cover_ink)?;
        }
        Ok(())
    });
}
