//! The typography panel (`09-typography.html`, `09-typography-2.html`), the
//! font list and the size screen (`09-typography-size.html`). Font and size
//! work; the other rows show the current values and open a stub.

use core::fmt::Write as _;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{open, strip};
use crate::{
    SCREEN_SIZE,
    fonts::{self, Family},
    gfx::{
        INK, Icon, IconSize,
        text::{self, Align, Buf},
    },
    nav::{Action, FONT_ROWS, Screen, Stub},
    reader::{
        doc::{Block, DocBuilder},
        engine::FontEngine,
        layout::{self, Settings},
    },
    strings as s,
    view::{Control, Frame, Row},
};

pub fn panel<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings, page: u8) {
    strip(frame, false);
    frame.header(s::TYPOGRAPHY, true);
    let inner = frame.preview();
    // A new screen comes with a full update, so the preview may be gray.
    preview(frame, inner, engine, settings, None);
    let other = open(Screen::Stub(Stub::TypographyOption));
    if page == 0 {
        let mut size = Buf::<16>::new();
        let mut spacing = Buf::<16>::new();
        // Short values: they fit.
        let _ = write!(size, "{} {}", settings.size, s::PX);
        decimal(&mut spacing, (settings.line_height + 5) / 10);
        let family = engine.map_or(fonts::BUILTIN, FontEngine::family);
        frame.row(&Row::link(s::FONT, open(Screen::Fonts { page: 0 })).value(family), true);
        frame.row(&Row::link(s::SIZE, open(Screen::Size)).value(size.as_str()), true);
        frame.row(&Row::link(s::LINE_SPACING, other).value(spacing.as_str()), true);
        // Not settable yet: a tap opens the stub that says so.
        let row = frame.setting(s::ALIGNMENT, Control::Seg { options: &s::ALIGNMENTS, on: usize::from(settings.justify) }, true);
        frame.tappable(row, other);
        frame.row(&Row::link(s::TEXT_DARKNESS, other), true);
        // Soft hyphens in the book always break.
        let row = frame.setting(s::HYPHENATION, Control::Toggle(true), false);
        frame.tappable(row, other);
    } else {
        let m = settings.margins;
        let mut values = [Buf::<16>::new(), Buf::new(), Buf::new(), Buf::new(), Buf::new(), Buf::new()];
        // In lines, from sixteenths of a line.
        decimal(&mut values[0], (u32::from(settings.paragraph_space) * 10 + 8) / 16);
        decimal(&mut values[1], (u32::from(settings.indent.max(0) as u16) * 10 + 8) / 16);
        let _ = write!(values[1], " {}", s::EM);
        for (v, px) in values[2..].iter_mut().zip([m.top, m.bottom, m.left, m.right]) {
            let _ = write!(v, "{px} {}", s::PX);
        }
        let labels = [s::PARAGRAPH_SPACING, s::FIRST_LINE_INDENT, s::TOP_MARGIN, s::BOTTOM_MARGIN, s::LEFT_MARGIN, s::RIGHT_MARGIN];
        let rows = core::array::from_fn::<_, 6, _>(|i| Row::link(labels[i], other).value(values[i].as_str()));
        frame.rows(&rows);
    }
    frame.pager(u16::from(page), 2);
}

/// Writes `tenths` as a decimal: "1.5", or "2" when whole.
fn decimal(buf: &mut Buf<16>, tenths: u32) {
    // At most a few digits: fits.
    let _ = if tenths.is_multiple_of(10) { write!(buf, "{}", tenths / 10) } else { write!(buf, "{}.{}", tenths / 10, tenths % 10) };
}

/// The font families, the current one checked, `FONT_ROWS` a page.
pub fn font_list<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, families: &[Family], current: &str, page: u16) {
    strip(frame, false);
    frame.header(s::FONT, true);
    let pages = families.len().div_ceil(FONT_ROWS).max(1);
    let page = usize::from(page).min(pages - 1);
    let first = page * FONT_ROWS;
    let shown = &families[first.min(families.len())..(first + FONT_ROWS).min(families.len())];
    if pages > 1 {
        frame.pager(page as u16, pages as u16);
    }
    for (i, family) in shown.iter().enumerate() {
        let mut sub = Buf::<32>::new();
        let builtin = matches!(family.faces[0], Some(fonts::Source::Builtin(_)));
        let _ = if builtin {
            write!(sub, "{} · {} {}", s::BUILT_IN, family.styles(), s::STYLES)
        } else {
            write!(sub, "{} {}", family.styles(), s::STYLES)
        };
        let row = Row::choice(&family.name, Action::PickFont((first + i) as u16), family.name == current).sub(sub.as_str());
        frame.row(&row, i + 1 < shown.len());
    }
}

/// Width of the size field between - and + (`.field.num`).
const FIELD: u32 = 260;
/// The - and + buttons (`.iconbtn`).
const BUTTON: u32 = 96;
/// Space between them (`--sp-3`).
const GAP: i32 = 24;

/// The body size with - and +, applied as it changes.
pub fn size<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings) {
    strip(frame, false);
    frame.header(s::SIZE, true);
    let inner = frame.preview();
    // Taps here change the preview with a fast update: black and white only.
    preview(frame, inner, engine, settings, Some(false));
    let area = frame.take(48 + BUTTON);
    let y = area.top_left.y + 48;
    let total = 2 * BUTTON as i32 + FIELD as i32 + 2 * GAP;
    let left = (SCREEN_SIZE.width as i32 - total) / 2;
    for (x, icon, step) in [(left, Icon::Minus, -1), (left + total - BUTTON as i32, Icon::Plus, 1)] {
        let button = Rectangle::new(Point::new(x, y), Size::new(BUTTON, BUTTON));
        let side = IconSize::L as i32;
        frame.icon(icon, IconSize::L, button.top_left + Point::new((BUTTON as i32 - side) / 2, (BUTTON as i32 - side) / 2), INK);
        frame.tappable(button, Action::SizeStep(step));
    }
    let field_x = left + BUTTON as i32 + GAP;
    let (big, unit) = (&text::BOLD_38, &text::REGULAR_30);
    let mut number = Buf::<8>::new();
    let _ = write!(number, "{}", settings.size);
    let gap = 10;
    let width = big.width(number.as_str()) + gap + unit.width(s::PX);
    let x = field_x + (FIELD as i32 - width) / 2;
    frame.text(big, number.as_str(), Point::new(x, y + (BUTTON as i32 - big.line_height()) / 2), FIELD, Align::Left, INK);
    let ux = x + big.width(number.as_str()) + gap;
    frame.text(unit, s::PX, Point::new(ux, y + (BUTTON as i32 - unit.line_height()) / 2 + 4), FIELD, Align::Left, INK);
    let underline = Rectangle::new(Point::new(field_x, y + BUTTON as i32 - 2), Size::new(FIELD, 2));
    frame.paint(|t| t.fill_solid(&underline, INK));
    let note = &text::REGULAR_26;
    let note_area = frame.take(16 + note.line_height() as u32);
    let width = SCREEN_SIZE.width - 64;
    frame.text(note, s::SIZE_NOTE, Point::new(32, note_area.top_left.y + 16), width, Align::Center, INK);
}

/// The sample paragraph in the reader's font and size. `gray`: force
/// anti-aliasing on or off; `None` keeps the engine's setting.
fn preview<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, engine: Option<&FontEngine>, settings: &Settings, gray: Option<bool>) {
    let Some(engine) = engine else { return };
    // Only drawing needs the layout, not hit-testing.
    frame.paint(|t| {
        let mut b = DocBuilder::new();
        b.start_block(Block::default());
        b.push_text(s::PREVIEW_TEXT);
        let doc = b.finish();
        let laid = layout::layout(&doc, engine, settings, area.size);
        let was = engine.gray();
        engine.set_gray(gray.unwrap_or(was));
        let result = layout::draw_page(&doc, &laid, 0, engine, settings, area, t);
        engine.set_gray(was);
        result
    });
}
