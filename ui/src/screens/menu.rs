//! Over the reader page: the reader menu (`07-reader-menu.html`), go to
//! (`07-reader-goto.html`); and the contents screen (`08-toc.html`).
//!
//! The menu and go to appear over the page with the tap update. Their
//! shapes are black and white only, with 1 px black lines where screens use
//! light gray (design rule 3); their text and icons have gray edges. Go to opens on
//! Chapter, the mode people use most, and its Chapter tab comes first.


use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Ctx, reader, strip};
use crate::{
    SCREEN_SIZE,
    gfx::{
        self, INK, Icon, IconSize, PAPER,
        text::{self, Align, Buf, Font},
    },
    nav::{Action, GoMode, Screen, Stub, TOC_ROWS},
    reader::Reader,
    strings as s,
    view::{Frame, RADIUS, Row},
};

/// Sizes from `design/kinda.css` (`.rtop`, `.rbot`, `.dialog`).
const TOP_BAR: u32 = 112;
const TOOL: u32 = 96;
const PAD: i32 = 8;
const BOTTOM_BAR: u32 = TOOL + 2 * PAD as u32 + LINE;
const LINE: u32 = 2;
const ICON_BUTTON: u32 = 96;
/// The dialog sits 200 px above the screen's bottom, 40 px from the sides.
const DIALOG_BOTTOM: i32 = 200;
const DIALOG_SIDE: i32 = 40;
const DIALOG_PAD: i32 = 32;
const GAP: i32 = 24;
const TABS: i32 = 80;
const CONTROL: i32 = 60;

/// The reader menu's tools, left to right; `Some` marks the one that's open.
const TOOLS: [(Icon, Tool); 5] =
    [(Icon::Toc, Tool::Contents), (Icon::Type, Tool::Type), (Icon::Goto, Tool::GoTo), (Icon::Ruled, Tool::Lines), (Icon::Statusbar, Tool::Status)];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Contents,
    Type,
    GoTo,
    Lines,
    Status,
}

impl Tool {
    fn action(self) -> Action {
        Action::Open(match self {
            Tool::Contents => Screen::Toc { page: 0 },
            Tool::Type => Screen::Typography { page: 0 },
            Tool::GoTo => Screen::GoTo { mode: GoMode::Chapter, value: 0 },
            Tool::Lines => Screen::Stub(Stub::RuledLines),
            Tool::Status => Screen::StatusBar { page: 0 },
        })
    }
}

/// The page with the menu's bars over it.
pub fn menu<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>) {
    reader::page_under(frame, reader, ctx);
    bars(frame, reader, None);
    // Anywhere else closes the menu.
    frame.tappable(Rectangle::new(Point::zero(), SCREEN_SIZE), Action::Menu(false));
}

/// The top bar (back, title and chapter, book) and the tool bar.
fn bars<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, active: Option<Tool>) {
    let w = SCREEN_SIZE.width;
    // Top: back leaves the book; the book button opens the library until
    // book details come with M4.
    let top = Rectangle::new(Point::zero(), Size::new(w, TOP_BAR));
    let line = Rectangle::new(Point::new(0, TOP_BAR as i32 - LINE as i32), Size::new(w, LINE));
    frame.paint(|t| {
        t.fill_solid(&top, PAPER)?;
        t.fill_solid(&line, INK)
    });
    let inner = TOP_BAR - LINE;
    let back = Rectangle::new(Point::zero(), Size::new(ICON_BUTTON, inner));
    let book = Rectangle::new(Point::new((w - ICON_BUTTON) as i32, 0), Size::new(ICON_BUTTON, inner));
    icon_in(frame, Icon::Back, IconSize::M, back, INK);
    icon_in(frame, Icon::Book, IconSize::M, book, INK);
    frame.tappable(back, Action::CloseBook);
    frame.tappable(book, Action::Open(Screen::Library { page: 0 }));
    let (title_font, sub_font) = (&text::BOLD_30, &text::REGULAR_26);
    let text_left = ICON_BUTTON as i32;
    let text_w = w - 2 * ICON_BUTTON;
    let block = title_font.line_height() + sub_font.line_height();
    let y = (inner as i32 - block) / 2;
    frame.text(title_font, &reader.book().title, Point::new(text_left, y), text_w, Align::Left, INK);
    let chapter = reader.chapter_title().unwrap_or("");
    frame.text(sub_font, chapter, Point::new(text_left, y + title_font.line_height()), text_w, Align::Left, INK);
    frame.tappable(top, Action::Nothing);

    // Bottom: five tools, icon only (design rule 15).
    let bar_top = (SCREEN_SIZE.height - BOTTOM_BAR) as i32;
    let bar = Rectangle::new(Point::new(0, bar_top), Size::new(w, BOTTOM_BAR));
    let line = Rectangle::new(Point::new(0, bar_top), Size::new(w, LINE));
    frame.paint(|t| {
        t.fill_solid(&bar, PAPER)?;
        t.fill_solid(&line, INK)
    });
    let tool_w = (w - 2 * PAD as u32) / TOOLS.len() as u32;
    for (i, (icon, tool)) in TOOLS.into_iter().enumerate() {
        let area = Rectangle::new(Point::new(PAD + (i as u32 * tool_w) as i32, bar_top + LINE as i32 + PAD), Size::new(tool_w, TOOL));
        let on = active == Some(tool);
        if on {
            frame.paint(|t| gfx::fill_rounded(t, area, RADIUS, INK));
        }
        icon_in(frame, icon, IconSize::L, area, if on { PAPER } else { INK });
        // Under go to, its own tool closes it and the others do nothing, so
        // nothing stacks on the dialog.
        let action = match active {
            None => tool.action(),
            Some(_) if on => Action::Back,
            Some(_) => Action::Nothing,
        };
        frame.tappable(area, action);
    }
    frame.tappable(bar, Action::Nothing);
}

fn icon_in<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, icon: Icon, size: IconSize, area: Rectangle, color: Gray4) {
    let side = size as u32;
    let at = area.top_left + Point::new(area.size.width.saturating_sub(side) as i32 / 2, area.size.height.saturating_sub(side) as i32 / 2);
    frame.icon(icon, size, at, color);
}

/// Go to: the page, the menu with Go to marked, and the dialog above it.
pub fn go_to<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, ctx: &Ctx<'_>, mode: GoMode, value: u16) {
    reader::page_under(frame, reader, ctx);
    bars(frame, reader, Some(Tool::GoTo));

    let (h2, body, bold) = (&text::BOLD_38, &text::REGULAR_30, &text::BOLD_30);
    let height = 2 * DIALOG_PAD + h2.line_height() + GAP + TABS + GAP + CONTROL + GAP + 2 * body.line_height() + GAP + CONTROL;
    let bottom = SCREEN_SIZE.height as i32 - DIALOG_BOTTOM;
    let dialog = Rectangle::new(
        Point::new(DIALOG_SIDE, bottom - height),
        Size::new(SCREEN_SIZE.width - 2 * DIALOG_SIDE as u32, height as u32),
    );
    frame.paint(|t| gfx::outline_rounded(t, dialog, RADIUS, LINE, INK, PAPER));
    let left = dialog.top_left.x + DIALOG_PAD;
    let width = dialog.size.width - 2 * DIALOG_PAD as u32;
    let mut y = dialog.top_left.y + DIALOG_PAD;
    frame.text(h2, s::GO_TO, Point::new(left, y), width, Align::Left, INK);
    y += h2.line_height() + GAP;

    // Tabs: Chapter first, then Percent. Underlined labels on a 1 px line.
    let tab_w = width / 2;
    for (i, (label, tab)) in [(s::CHAPTER, GoMode::Chapter), (s::PERCENT, GoMode::Percent)].into_iter().enumerate() {
        let area = Rectangle::new(Point::new(left + (i as u32 * tab_w) as i32, y), Size::new(tab_w, TABS as u32));
        let on = tab == mode;
        let font = if on { bold } else { body };
        frame.text(font, label, Point::new(area.top_left.x, y + (TABS - font.line_height()) / 2), tab_w, Align::Center, INK);
        let thick = if on { 5 } else { LINE as i32 };
        let underline = Rectangle::new(Point::new(area.top_left.x, y + TABS - thick), Size::new(tab_w, thick as u32));
        frame.paint(|t| t.fill_solid(&underline, INK));
        frame.tappable(area, Action::GoMode(tab));
    }
    y += TABS + GAP;

    // Steps: -10 -1 [value] +1 +10, the field 1.4 times a button.
    let unit = (width as i32 - 4 * 8) * 10 / 54;
    let mut x = left;
    for (label, step) in [("−10", -10), ("−1", -1), ("", 0), ("+1", 1), ("+10", 10)] {
        let w = if step == 0 { width as i32 - 4 * unit - 4 * 8 } else { unit };
        let area = Rectangle::new(Point::new(x, y), Size::new(w as u32, CONTROL as u32));
        if step == 0 {
            let mut field = Buf::<16>::new();
            // Fits: at most "65536" or "100%".
            match mode {
                GoMode::Chapter => field.write_cut(format_args!("{}", u32::from(value) + 1)),
                GoMode::Percent => field.write_cut(format_args!("{value}%")),
            }
            frame.text(body, field.as_str(), Point::new(x, y + (CONTROL - body.line_height()) / 2), w as u32, Align::Center, INK);
            let underline = Rectangle::new(Point::new(x, y + CONTROL - LINE as i32), Size::new(w as u32, LINE));
            frame.paint(|t| t.fill_solid(&underline, INK));
        } else {
            frame.text(bold, label, Point::new(x, y + (CONTROL - bold.line_height()) / 2), w as u32, Align::Center, INK);
            frame.tappable(area, Action::GoStep(step));
        }
        x += w + 8;
    }
    y += CONTROL + GAP;

    // What the value means: the entry's title, or where the percent lands.
    let mut note = Buf::<160>::new();
    let book = reader.book();
    let entry = match mode {
        GoMode::Chapter => Some(usize::from(value)),
        GoMode::Percent => reader.toc_at_progress(f32::from(value) / 100.0),
    };
    let title = entry.and_then(|i| book.toc().get(i)).map(|e| e.title.as_str());
    let count = book.toc().len();
    // Cut-off notes still read; the buffer only limits very long titles.
    match (mode, title) {
        (GoMode::Chapter, Some(t)) => note.write_cut(format_args!("{t} · {} {} {count}", u32::from(value) + 1, s::OF)),
        (GoMode::Chapter, None) => note.write_cut(format_args!("{} {} {} {}", s::CHAPTER, u32::from(value) + 1, s::OF, book.chapter_count())),
        (GoMode::Percent, Some(t)) => note.write_cut(format_args!("{value}% {} {t}", s::IS_IN)),
        (GoMode::Percent, None) => note.write_cut(format_args!("{value}%")),
    }
    let mut ny = y;
    for line in body.wrap(note.as_str(), width as i32, 2) {
        frame.text(body, line, Point::new(left, ny), width, Align::Left, INK);
        ny += body.line_height();
    }
    y += 2 * body.line_height() + GAP;

    // Actions: Cancel as text, Go filled (rule: the primary action only).
    let half = (width as i32 - 16) / 2;
    let cancel = Rectangle::new(Point::new(left, y), Size::new(half as u32, CONTROL as u32));
    let go = Rectangle::new(Point::new(left + half + 16, y), Size::new(half as u32, CONTROL as u32));
    button(frame, bold, s::CANCEL, cancel, false);
    button(frame, bold, s::GO, go, true);
    frame.tappable(cancel, Action::Back);
    frame.tappable(go, Action::GoConfirm);
    // Taps elsewhere in the dialog do nothing; outside it close go to.
    frame.tappable(dialog, Action::Nothing);
    frame.tappable(Rectangle::new(Point::zero(), SCREEN_SIZE), Action::Back);
}

fn button<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, font: &'static Font, label: &str, area: Rectangle, primary: bool) {
    let ink = if primary {
        frame.paint(|t| gfx::fill_rounded(t, area, RADIUS, INK));
        PAPER
    } else {
        INK
    };
    let y = area.top_left.y + (area.size.height as i32 - font.line_height()) / 2;
    frame.text(font, label, Point::new(area.top_left.x, y), area.size.width, Align::Center, ink);
}

/// The contents, a page of entries with the current one marked and where
/// each starts in the book.
pub fn toc<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, reader: &Reader, page: u16) {
    strip(frame, false);
    frame.header(s::CONTENTS, true);
    let toc = reader.book().toc();
    if toc.is_empty() {
        return frame.empty(Icon::Toc, s::NO_CONTENTS, s::NO_CONTENTS_HINT);
    }
    let pages = toc.len().div_ceil(TOC_ROWS);
    let page = usize::from(page).min(pages - 1);
    frame.pager(page as u16, pages as u16);
    let current = reader.toc_index();
    let first = page * TOC_ROWS;
    let shown = first..(first + TOC_ROWS).min(toc.len());
    let last = shown.end;
    for i in shown {
        let mut value = Buf::<32>::new();
        let percent = (reader.toc_progress(i) * 100.0) as u32;
        // Fits: "Reading · 100%".
        if current == Some(i) { value.write_cut(format_args!("{} · {percent}%", s::READING)) } else { value.write_cut(format_args!("{percent}%")) }
        let level = toc[i].level.min(3);
        // A part heading (a top entry with entries under it) is bold with no
        // percent, as in the mockup's "Volume I".
        let part = level == 0 && toc.get(i + 1).is_some_and(|next| next.level > 0) && current != Some(i);
        let mut row = Row::link(&toc[i].title, Action::TocEntry(i as u16)).entry(level, current == Some(i));
        if part {
            row = row.bold();
        } else {
            row = row.value(value.as_str());
        }
        frame.row(&row, i + 1 < last);
    }
}
