//! The library (`04-library-*.html`): every book as a list with small covers
//! or a cover grid, sorted and filtered by folder, with its empty, no card and
//! indexing states; and book details (`05-book-details*.html`). A tap on a
//! book opens it; a long press shows its details.

use alloc::string::String;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Details, LibraryPage, Shown, Status, home, overlay, strip};
use crate::{
    gfx::{self, INK, Icon, IconSize, PAPER, STROKE, TINT, text::{self, Align, Buf}},
    library::{self, Library, Sort, View},
    nav::{Action, Pick, Screen},
    stats::Timestamp,
    storage::StorageError,
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, RADIUS, RADIUS_S},
};

/// Sizes from `design/kinda.css` and `build.py`.
const ROW_BOOK: u32 = 108;
const THUMB: Size = Size::new(super::COVER_S.0 as u32, super::COVER_S.1 as u32);
const TILE: Size = Size::new(super::COVER_GRID.0 as u32, super::COVER_GRID.1 as u32);
const FILTERS: u32 = 96;
const GAP: i32 = 24;
const TILE_ROW_GAP: i32 = 28;
const MENU_ROW: i32 = 96;
const MENU_TOP: i32 = 236;
/// Characters of a title the delete dialog quotes: about two lines.
const MAX_DIALOG_TITLE: usize = 60;
/// A popup's top edge (`.dialog`).
const POPUP_TOP: i32 = 380;
/// Between a popup's title and the text under it.
const POPUP_TITLE_GAP: i32 = 24;

/// The library screen. `books`: `None` until it's first read.
/// `pick`: the picker open over it, drawn by `pick`.
pub fn library<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: Option<Result<&Library, &StorageError>>, page: &LibraryPage, pick: Option<Pick>) {
    strip(frame, false);
    let books = match books {
        Some(Ok(books)) if !books.is_empty() => books,
        Some(Err(StorageError::NoCard)) => {
            frame.header(s::LIBRARY, true);
            return frame.empty(Icon::Sd, s::NO_CARD_TITLE, s::NO_CARD);
        }
        Some(Err(_)) => {
            frame.header(s::LIBRARY, true);
            return frame.empty(Icon::Alert, s::NO_CARD_TITLE, s::CARD_ERROR);
        }
        Some(Ok(_)) | None => {
            frame.header(s::LIBRARY, true);
            return frame.empty(Icon::Book, s::NO_BOOKS, s::NO_BOOKS_HINT);
        }
    };
    let (toggle, view) = match books.view() {
        View::List => (Icon::Grid, View::Grid),
        View::Grid => (Icon::List, View::List),
    };
    frame.header_action(s::LIBRARY, toggle, Action::SetView(view));
    filters(frame, books, pick);
    frame.pager(page.page, u16::try_from(books.pages()).unwrap_or(u16::MAX));
    match books.view() {
        View::List => {
            for (i, shown) in page.books.iter().enumerate() {
                book_row(frame, books, shown, i + 1 < page.books.len());
            }
        }
        View::Grid => grid(frame, books, &page.books),
    }
    if let Some((done, total)) = books.indexing().filter(|_| page.popup) {
        indexing(frame, done, total);
    }
}

/// The folder and sort pickers, and the book count (`.filters`).
fn filters<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: &Library, open: Option<Pick>) {
    let area = frame.take(FILTERS);
    let folder = books.folder().and_then(|i| books.folders().get(i)).map_or(s::ALL_FOLDERS, String::as_str);
    let mut x = LEFT;
    for (label, pick) in [(folder, Pick::Folder), (sort_label(books.sort()), Pick::Sort)] {
        x = select(frame, label, pick, open == Some(pick), x, area.top_left.y) + GAP;
    }
    let mut count = Buf::<24>::new();
    match books.indexing() {
        Some(_) => count.write_cut(format_args!("{}", s::INDEXING)),
        // Fits: "2000 books".
        None => count.write_cut(format_args!("{} {}", books.shown().len(), s::BOOKS)),
    }
    let font = &text::REGULAR_26;
    let right = LEFT + CONTENT_WIDTH as i32;
    let width = (right - x).max(0) as u32;
    frame.text(font, count.as_str(), Point::new(x, area.top_left.y + (FILTERS as i32 - font.line_height()) / 2), width, Align::Right, INK);
}

/// "Recent ⌄": a label and a chevron that opens a picker; inverted while it's
/// open (`.select`, `.select.inv`). Returns its right edge.
fn select<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, label: &str, pick: Pick, open: bool, left: i32, top: i32) -> i32 {
    let font = &text::REGULAR_30;
    let pad = if open { 16 } else { 0 };
    let label_w = font.width(label).min(CONTENT_WIDTH as i32 / 2);
    let width = pad + label_w + 8 + IconSize::S as i32 + pad;
    let control = Rectangle::new(Point::new(left, top + (FILTERS as i32 - 60) / 2), Size::new(width as u32, 60));
    let (fill, ink) = if open { (INK, PAPER) } else { (PAPER, INK) };
    if open {
        frame.paint(|t| gfx::fill_rounded(t, control, RADIUS, fill));
    }
    let mid = control.top_left.y + 30;
    frame.text(font, label, Point::new(left + pad, mid - font.line_height() / 2), label_w as u32, Align::Left, ink);
    frame.icon(Icon::ChevronDown, IconSize::S, Point::new(left + pad + label_w + 8, mid - IconSize::S as i32 / 2), ink);
    frame.tappable(Rectangle::new(Point::new(left, top), Size::new(width as u32, FILTERS)), Action::Open(Screen::LibraryPick(pick)));
    left + width
}

fn sort_label(sort: Sort) -> &'static str {
    match sort {
        Sort::Recent => s::SORT_RECENT,
        Sort::Title => s::SORT_TITLE,
        Sort::Author => s::SORT_AUTHOR,
    }
}

/// "38%", "Done" with a check, or "New".
fn status_text(status: Status, out: &mut Buf<8>) -> bool {
    match status {
        Status::New => out.write_cut(format_args!("{}", s::NEW)),
        // Fits: at most "100%".
        Status::Reading(p) => out.write_cut(format_args!("{p}%")),
        Status::Done => out.write_cut(format_args!("{}", s::DONE)),
    }
    status == Status::Done
}

/// One book row: thumbnail, title, author, status (`.row.book`).
fn book_row<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: &Library, shown: &Shown, divider: bool) {
    let area = frame.take(ROW_BOOK);
    let Some(book) = books.book(usize::from(shown.book)) else { return };
    let y = area.top_left.y;
    let h = ROW_BOOK as i32;
    let thumb = Rectangle::new(Point::new(LEFT, y + (h - THUMB.height as i32) / 2), THUMB);
    match &shown.cover {
        Some(image) => home::real_cover(frame, image, thumb),
        None => no_cover(frame, books, &book.title, thumb),
    }
    let left = LEFT + THUMB.width as i32 + GAP;
    let mut right = LEFT + CONTENT_WIDTH as i32;
    let small = &text::REGULAR_26;
    let mut status = Buf::<8>::new();
    let check = status_text(shown.status, &mut status);
    let w = small.width(status.as_str());
    frame.text(small, status.as_str(), Point::new(right - w, y + (h - small.line_height()) / 2), w as u32, Align::Right, INK);
    right -= w;
    if check {
        right -= 6 + IconSize::S as i32;
        frame.icon(Icon::Check, IconSize::S, Point::new(right, y + (h - IconSize::S as i32) / 2), INK);
    }
    right -= GAP;
    let label = &text::BOLD_30;
    let width = (right - left).max(0) as u32;
    let top = y + (h - label.line_height() - 2 - small.line_height()) / 2;
    frame.text(label, &book.title, Point::new(left, top), width, Align::Left, INK);
    frame.text(small, &book.author, Point::new(left, top + label.line_height() + 2), width, Align::Left, INK);
    if divider {
        frame.paint(|t| gfx::dotted_line(t, LEFT, y + h - 1, CONTENT_WIDTH, INK));
    }
    frame.tappable(area, Action::OpenBook(shown.book));
}

/// Three covers a row, each with its title and status (`.grid`, `.tile`).
fn grid<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: &Library, page: &[Shown]) {
    let (title, small) = (&text::BOLD_22, &text::REGULAR_22);
    let tile_h = TILE.height as i32 + 10 + title.line_height() + small.line_height();
    let area = frame.rest();
    let gap = (CONTENT_WIDTH as i32 - 3 * TILE.width as i32) / 2;
    for (i, shown) in page.iter().enumerate() {
        let Some(book) = books.book(usize::from(shown.book)) else { continue };
        // Fits: a page holds 6 tiles.
        let (col, row) = ((i % 3) as i32, (i / 3) as i32);
        let at = Point::new(LEFT + col * (TILE.width as i32 + gap), area.top_left.y + 16 + row * (tile_h + TILE_ROW_GAP));
        let cover = Rectangle::new(at, TILE);
        match &shown.cover {
            Some(image) => home::real_cover(frame, image, cover),
            None => no_cover(frame, books, &book.title, cover),
        }
        let y = at.y + TILE.height as i32 + 10;
        frame.text(title, &book.title, Point::new(at.x, y), TILE.width, Align::Left, INK);
        let mut status = Buf::<8>::new();
        status_text(shown.status, &mut status);
        frame.text(small, status.as_str(), Point::new(at.x, y + title.line_height()), TILE.width, Align::Left, INK);
        frame.tappable(Rectangle::new(at, Size::new(TILE.width, tile_h as u32)), Action::OpenBook(shown.book));
    }
}

/// The "Indexing" popup over the library: "Reading the SD card: 96 of 214
/// books", a bar, and a note. Modal: taps do nothing until it goes.
fn indexing<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, done: usize, total: usize) {
    let (small, xs) = (&text::REGULAR_26, &text::REGULAR_22);
    let (Point { x: left, mut y }, inner) = popup(frame, s::INDEXING, small.line_height() + 14 + 8 + 14 + xs.line_height());
    let mut line = Buf::<64>::new();
    // Fits: the numbers are at most 4 digits.
    line.write_cut(format_args!("{} {done} {} {total} {}", s::READING_CARD, s::OF, s::BOOKS));
    frame.text(small, line.as_str(), Point::new(left, y), inner, Align::Left, INK);
    y += small.line_height() + 14;
    progress_bar(frame, Point::new(left, y), inner, done * 100 / total.max(1));
    y += 8 + 14;
    frame.text(xs, s::INDEXING_NOTE, Point::new(left, y), inner, Align::Left, INK);
}

/// The "Loading" popup, over whatever the frame shows: `note` says what is
/// going on.
pub fn loading<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, note: &str) {
    let small = &text::REGULAR_26;
    let (at, inner) = popup(frame, s::LOADING, small.line_height());
    frame.text(small, note, at, inner, Align::Left, INK);
}

/// A modal popup with `title` and room for `body` px under it. Returns the
/// body's top-left corner and width.
fn popup<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, title: &str, body: i32) -> (Point, u32) {
    let h2 = &text::BOLD_38;
    let (side, pad) = (40, 32);
    let width = crate::SCREEN_SIZE.width as i32 - 2 * side;
    let inner = (width - 2 * pad) as u32;
    let height = 2 * pad + h2.line_height() + POPUP_TITLE_GAP + body;
    let area = Rectangle::new(Point::new(side, POPUP_TOP), Size::new(width as u32, height as u32));
    frame.tappable_over(Rectangle::new(Point::zero(), crate::SCREEN_SIZE), Action::Nothing);
    frame.paint(|t| gfx::outline_rounded(t, area, RADIUS, 2, INK, PAPER));
    let at = area.top_left + Point::new(pad, pad);
    frame.text(h2, title, at, inner, Align::Left, INK);
    (at + Point::new(0, h2.line_height() + POPUP_TITLE_GAP), inner)
}

/// A progress bar: a light track and the done part in black.
fn progress_bar<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, at: Point, width: u32, percent: usize) {
    let track = Rectangle::new(at, Size::new(width, 8));
    // Fits: percent is at most 100.
    let done = Rectangle::new(at, Size::new(width * percent.min(100) as u32 / 100, 8));
    frame.paint(|t| {
        gfx::fill_rounded(t, track, 2, TINT)?;
        gfx::fill_rounded(t, done, 2, INK)
    });
}

/// Where a book has no cover: an empty outline while indexing (covers come
/// after it), else a light card with the title.
fn no_cover<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: &Library, title: &str, area: Rectangle) {
    if books.indexing().is_some() {
        frame.paint(|t| gfx::outline_rounded(t, area, RADIUS_S, 1, STROKE, PAPER));
    } else {
        placeholder(frame, title, area);
    }
}

/// A book without a cover: a light card with the title.
fn placeholder<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, title: &str, area: Rectangle) {
    let font = if area.size.width > THUMB.width { &text::REGULAR_22 } else { &text::REGULAR_20 };
    let pad = 6;
    let width = area.size.width.saturating_sub(2 * pad as u32);
    frame.paint(|t| {
        gfx::outline_rounded(t, area, RADIUS_S, 1, INK, TINT)?;
        let mut y = area.top_left.y + pad;
        for line in font.wrap(title, width as i32, 3) {
            font.draw_line(t, line, Point::new(area.top_left.x + pad, y + font.baseline()), width, Align::Center, text::Paint::on(INK, TINT))?;
            y += font.line_height();
        }
        Ok(())
    });
}

/// The sort or folder picker, over the library (`.menu`).
pub fn pick<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, books: Option<&Library>, pick: Pick) {
    let Some(books) = books else { return };
    // A tap outside the menu closes it; the menu's rows are checked later,
    // so they win over this.
    frame.tappable_over(Rectangle::new(Point::zero(), crate::SCREEN_SIZE), Action::Back);
    let (left, width) = match pick {
        Pick::Sort => (250, 340),
        Pick::Folder => (30, 400),
    };
    let mut options: [(&str, Action, bool); library::MAX_FOLDERS + 1] = [("", Action::Nothing, false); library::MAX_FOLDERS + 1];
    let n = match pick {
        Pick::Sort => {
            for (slot, sort) in options.iter_mut().zip(Sort::ALL) {
                *slot = (sort_label(sort), Action::SetSort(sort), books.sort() == sort);
            }
            Sort::ALL.len()
        }
        Pick::Folder => {
            if let Some(first) = options.first_mut() {
                *first = (s::ALL_FOLDERS, Action::SetFolder(None), books.folder().is_none());
            }
            for ((slot, folder), i) in options.iter_mut().skip(1).zip(books.folders()).zip(0u8..) {
                *slot = (folder.as_str(), Action::SetFolder(Some(i)), books.folder() == Some(usize::from(i)));
            }
            books.folders().len() + 1
        }
    };
    let shown = options.get(..n).unwrap_or(&[]);
    // Fits: at most 13 rows.
    let height = shown.len() as i32 * MENU_ROW + 4;
    let menu = Rectangle::new(Point::new(left, MENU_TOP), Size::new(width, height as u32));
    frame.paint(|t| gfx::outline_rounded(t, menu, RADIUS, 2, INK, PAPER));
    let font = &text::REGULAR_30;
    let bold = &text::BOLD_30;
    let inner_left = left + 24;
    let inner_w = width as i32 - 48;
    for (i, &(label, action, on)) in shown.iter().enumerate() {
        // Fits: at most 13 rows.
        let y = MENU_TOP + 2 + i as i32 * MENU_ROW;
        if on {
            frame.icon(Icon::Check, IconSize::M, Point::new(inner_left, y + (MENU_ROW - IconSize::M as i32) / 2), INK);
        }
        let text_left = inner_left + IconSize::M as i32 + 16;
        let f = if on { bold } else { font };
        let text_w = (inner_w - (text_left - inner_left)).max(0) as u32;
        frame.text(f, label, Point::new(text_left, y + (MENU_ROW - f.line_height()) / 2), text_w, Align::Left, INK);
        if i + 1 < shown.len() {
            frame.paint(|t| gfx::dotted_line(t, inner_left, y + MENU_ROW - 1, inner_w as u32, INK));
        }
        frame.tappable_over(Rectangle::new(Point::new(left, y), Size::new(width, MENU_ROW as u32)), action);
    }
}

/// Book details: cover, title, author, progress, facts, and what to do.
pub fn details<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, details: Option<&Details>, now: Option<Timestamp>) {
    strip(frame, false);
    frame.header(s::BOOK_DETAILS, true);
    let Some(d) = details else { return };
    let cover_l = Size::new(super::COVER_L.0 as u32, super::COVER_L.1 as u32);
    let area = frame.take(32 + cover_l.height + 32);
    let top = area.top_left.y + 32;
    let cover = Rectangle::new(Point::new(LEFT, top), cover_l);
    match &d.cover {
        Some(image) => home::real_cover(frame, image, cover),
        None => placeholder(frame, &d.title, cover),
    }
    let left = LEFT + cover_l.width as i32 + 32;
    let width = CONTENT_WIDTH - cover_l.width - 32;
    let (title, author, small) = (&text::BOLD_38, &text::REGULAR_30, &text::REGULAR_26);
    let title_lh = title.size as i32 * 23 / 20; // line-height 1.15
    let mut y = top;
    for line in title.wrap(&d.title, width as i32, 4) {
        frame.paint(|t| title.draw_line(t, line, Point::new(left, y + title.baseline_in(title_lh)), width, Align::Left, INK));
        y += title_lh;
    }
    frame.text(author, &d.author, Point::new(left, y + 8), width, Align::Left, INK);
    let bottom = top + cover_l.height as i32;
    let mut line = Buf::<8>::new();
    status_text(d.status, &mut line);
    frame.text(small, line.as_str(), Point::new(left, bottom - small.line_height()), width, Align::Left, INK);
    let percent = match d.status {
        Status::New => 0,
        Status::Reading(p) => usize::from(p),
        Status::Done => 100,
    };
    progress_bar(frame, Point::new(left, bottom - small.line_height() - 16), width, percent);

    let last = d.read_at.map(|at| library::when(at, now));
    let mut format = Buf::<32>::new();
    let kind = if d.epub { "EPUB" } else { "TXT" };
    // Fits: "EPUB · 9999.9 MB".
    match d.size {
        0..1_000_000 => format.write_cut(format_args!("{kind} · {} KB", d.size.div_ceil(1000))),
        _ => format.write_cut(format_args!("{kind} · {}.{} MB", d.size / 1_000_000, d.size % 1_000_000 / 100_000)),
    }
    let folder = if d.folder.is_empty() { s::SD_CARD } else { d.folder.as_str() };
    let facts = [(s::LAST_READ, last.as_ref().map_or(s::NEVER_READ, |b| b.as_str())), (s::FORMAT, format.as_str()), (s::FOLDER, folder)];
    frame.facts(&facts);

    // The buttons sit at the bottom: open, mark finished or unread, delete.
    let book = d.book;
    let open = if d.status == Status::New { s::START_READING } else { s::CONTINUE_READING };
    let buttons = frame.take_bottom(32 + 60 + 16 + 60 + 16 + 60 + 32);
    let mut y = buttons.top_left.y + 32;
    button(frame, Rectangle::new(Point::new(LEFT, y), Size::new(CONTENT_WIDTH, 60)), open, None, true, Action::OpenBook(book));
    y += 60 + 16;
    let half = (CONTENT_WIDTH - 16) / 2;
    button(frame, Rectangle::new(Point::new(LEFT, y), Size::new(half, 60)), s::MARK_FINISHED, Some(Icon::Check), false, Action::MarkFinished(book));
    button(frame, Rectangle::new(Point::new(LEFT + half as i32 + 16, y), Size::new(half, 60)), s::MARK_UNREAD, None, false, Action::MarkUnread(book));
    y += 60 + 16;
    let delete = Action::Open(Screen::DeleteBook { book });
    button(frame, Rectangle::new(Point::new(LEFT, y), Size::new(CONTENT_WIDTH, 60)), s::DELETE_BOOK, Some(Icon::Trash), false, delete);
}

/// A button: filled black if `primary`, else text only (design rule).
pub(super) fn button<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, label: &str, icon: Option<Icon>, primary: bool, action: Action) {
    let ink = if primary { PAPER } else { INK };
    if primary {
        frame.paint(|t| gfx::fill_rounded(t, area, RADIUS, INK));
    }
    let font = &text::BOLD_30;
    let icon_w = icon.map_or(0, |_| IconSize::S as i32 + 12);
    let label_w = font.width(label).min(area.size.width as i32 - icon_w);
    let left = area.top_left.x + (area.size.width as i32 - icon_w - label_w) / 2;
    let mid = area.top_left.y + area.size.height as i32 / 2;
    if let Some(icon) = icon {
        frame.icon(icon, IconSize::S, Point::new(left, mid - IconSize::S as i32 / 2), ink);
    }
    frame.text(font, label, Point::new(left + icon_w, mid - font.line_height() / 2), label_w.max(0) as u32, Align::Left, ink);
    frame.tappable(area, action);
}

/// "Delete this book?" over the details.
pub fn delete<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, details: Option<&Details>) {
    let Some(d) = details else { return };
    let mut body = alloc::string::String::new();
    body.push('"');
    // Two lines of title at most, so the warning itself always shows.
    match d.title.char_indices().nth(MAX_DIALOG_TITLE) {
        Some((end, _)) => {
            body.push_str(d.title.get(..end).unwrap_or(""));
            body.push('…');
        }
        None => body.push_str(&d.title),
    }
    body.push_str(s::DELETE_BODY);
    overlay::dialog(frame, None, s::DELETE_TITLE, &body, &[(s::CANCEL, Action::Back, false), (s::DELETE, Action::DeleteBook(d.book), true)]);
}
