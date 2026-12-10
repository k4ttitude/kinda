//! The typography panel in three pages, Text, Layout and Features
//! (`09-typography.html`, `09-typography-2.html`, rearranged), the font list,
//! and the stepper screen (`09-typography-size.html`) that sets each number
//! on them. Only Focus reading still opens a stub.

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
    nav::{Action, FONT_ROWS, Screen, Stepped, Stub},
    reader::{
        doc::{Block, DocBuilder},
        engine::{FontEngine, Hinting, Render},
        layout::{self, Settings, Side},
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
    let render = engine.map_or(Render::default(), FontEngine::render);
    match page {
        0 => {
            frame.group(s::TEXT, None);
            let family = engine.map_or(fonts::BUILTIN, FontEngine::family);
            frame.row(&Row::link(s::FONT, open(Screen::Fonts { page: 0 })).value(family), true);
            value_row(frame, Stepped::Size, settings, render, true);
            // Line spacing stays here, not under Layout: it's the one I change often.
            value_row(frame, Stepped::LineSpacing, settings, render, true);
            frame.choice(s::ALIGNMENT, &s::ALIGNMENTS, usize::from(settings.justify), &[Action::SetJustify(false), Action::SetJustify(true)], true);
            value_row(frame, Stepped::Darkness, settings, render, true);
            value_row(frame, Stepped::Weight, settings, render, false);
        }
        1 => {
            frame.group(s::LAYOUT, None);
            let rows = [Stepped::ParagraphSpacing, Stepped::Indent].into_iter().chain(Side::ALL.map(Stepped::Margin));
            for (i, which) in rows.enumerate() {
                value_row(frame, which, settings, render, i < 5);
            }
        }
        _ => {
            frame.group(s::FEATURES, None);
            // Focus reading isn't built yet: a tap opens the stub that says so.
            let toggles = [
                (s::HYPHENATION, settings.hyphenate, Action::SetHyphenation(!settings.hyphenate)),
                (s::BOOK_FONTS, settings.book_fonts, Action::SetBookFonts(!settings.book_fonts)),
                (s::FOCUS_READING, false, other),
            ];
            for (label, on, action) in toggles {
                let row = frame.setting(label, Control::Toggle(on), true);
                frame.tappable(row, action);
            }
            frame.row(&Row::link(s::RULED_LINES, open(Screen::Stub(Stub::RuledLines))), true);
            let hintings = [Hinting::Off, Hinting::Light, Hinting::Full];
            let on = hintings.iter().position(|&h| h == render.hinting).unwrap_or(0);
            frame.choice(s::HINTING, &s::HINTINGS, on, &hintings.map(Action::SetHinting), false);
        }
    }
    frame.pager(u16::from(page), 3);
}

/// Writes `v` sixteenths as a number with up to two decimals: "0.25", "1",
/// or with `signed` "+0.5".
fn sixteenths(buf: &mut Buf<16>, v: i32, signed: bool) {
    let sign = match v.signum() {
        1 if signed => "+",
        -1 => "-",
        _ => "",
    };
    let hundredths = v.unsigned_abs() * 100 / 16;
    let (whole, part) = (hundredths / 100, hundredths % 100);
    // Short numbers: fits.
    if part == 0 {
        buf.write_cut(format_args!("{sign}{whole}"))
    } else if part % 10 == 0 {
        buf.write_cut(format_args!("{sign}{whole}.{}", part / 10))
    } else {
        buf.write_cut(format_args!("{sign}{whole}.{part:02}"))
    }
}

/// Writes `tenths` as a decimal: "1.5", or "2" when whole.
fn decimal(buf: &mut Buf<16>, tenths: u32) {
    // At most a few digits: fits.
    if tenths.is_multiple_of(10) { buf.write_cut(format_args!("{}", tenths / 10)) } else { buf.write_cut(format_args!("{}.{}", tenths / 10, tenths % 10)) }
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
        if builtin {
            sub.write_cut(format_args!("{} · {} {}", s::BUILT_IN, family.styles(), s::STYLES))
        } else {
            sub.write_cut(format_args!("{} {}", family.styles(), s::STYLES))
        }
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

/// How a stepped value reads and steps.
struct Spec {
    title: &'static str,
    unit: &'static str,
    note: &'static str,
    /// What one - or + changes, in the value's units.
    by: i8,
    /// Preview in gray: darkness and weight only show in the grays. The
    /// others preview in black and white with a fast update.
    gray: bool,
}

fn spec(which: Stepped) -> Spec {
    let plain = |title, unit, note, by| Spec { title, unit, note, by, gray: false };
    match which {
        Stepped::Size => plain(s::SIZE, s::PX, s::SIZE_NOTE, 1),
        Stepped::LineSpacing => plain(s::LINE_SPACING, "", s::LINE_SPACING_NOTE, 10),
        Stepped::Margin(Side::Top) => plain(s::TOP_MARGIN, s::PX, s::END_MARGIN_NOTE, 4),
        Stepped::Margin(Side::Bottom) => plain(s::BOTTOM_MARGIN, s::PX, s::END_MARGIN_NOTE, 4),
        Stepped::Margin(Side::Left) => plain(s::LEFT_MARGIN, s::PX, s::SIDE_MARGIN_NOTE, 4),
        Stepped::Margin(Side::Right) => plain(s::RIGHT_MARGIN, s::PX, s::SIDE_MARGIN_NOTE, 4),
        Stepped::ParagraphSpacing => plain(s::PARAGRAPH_SPACING, s::LINES, s::PARAGRAPH_SPACING_NOTE, 4),
        // 0.2 em: tenths round-trip through `Settings::indent`'s 1/16 em.
        Stepped::Indent => plain(s::FIRST_LINE_INDENT, s::EM, s::INDENT_NOTE, 2),
        Stepped::Darkness => Spec { title: s::TEXT_DARKNESS, unit: s::PERCENT_SIGN, note: s::DARKNESS_NOTE, by: 10, gray: true },
        Stepped::Weight => Spec { title: s::TEXT_WEIGHT, unit: s::PX, note: s::WEIGHT_NOTE, by: 4, gray: true },
    }
}

/// `which`'s current value as a number, without its unit: the one place
/// each value is formatted, for its row and its stepper alike.
fn number(which: Stepped, settings: &Settings, render: Render) -> Buf<16> {
    let mut b = Buf::new();
    // Short numbers: they fit.
    match which {
        Stepped::Size => drop(write!(b, "{}", settings.size)),
        Stepped::LineSpacing => decimal(&mut b, (settings.line_height + 5) / 10),
        Stepped::Margin(side) => drop(write!(b, "{}", settings.margins.get(side))),
        Stepped::ParagraphSpacing => sixteenths(&mut b, i32::from(settings.paragraph_space), false),
        Stepped::Indent => decimal(&mut b, layout::tenths(settings.indent).max(0) as u32),
        Stepped::Darkness => drop(write!(b, "{}", render.darkness)),
        Stepped::Weight => sixteenths(&mut b, i32::from(render.weight16), true),
    }
    b
}

/// The unit after a number: none for a bare factor, "%" tight, others after
/// a space.
fn unit_gap(unit: &str) -> &'static str {
    if unit.is_empty() || unit == s::PERCENT_SIGN { "" } else { " " }
}

/// A panel row for `which`, its value and unit on the right, opening its
/// stepper.
fn value_row<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, which: Stepped, settings: &Settings, render: Render, divider: bool) {
    let sp = spec(which);
    let mut value = number(which, settings, render);
    // Short: fits.
    value.write_cut(format_args!("{}{}", unit_gap(sp.unit), sp.unit));
    frame.row(&Row::link(sp.title, open(Screen::Step(which))).value(value.as_str()), divider);
}

/// The stepper screen for `which`: the preview, its value with - and +, and
/// a note. Changes apply as they're made.
pub fn stepper<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings, which: Stepped) {
    let sp = spec(which);
    let render = engine.map_or(Render::default(), FontEngine::render);
    let number = number(which, settings, render);
    let number = number.as_str();
    strip(frame, false);
    frame.header(sp.title, true);
    let inner = frame.preview();
    preview(frame, inner, engine, settings, (!sp.gray).then_some(false));
    let area = frame.take(48 + BUTTON);
    let y = area.top_left.y + 48;
    let total = 2 * BUTTON as i32 + FIELD as i32 + 2 * GAP;
    let left = (SCREEN_SIZE.width as i32 - total) / 2;
    for (x, icon, step) in [(left, Icon::Minus, -sp.by), (left + total - BUTTON as i32, Icon::Plus, sp.by)] {
        let button = Rectangle::new(Point::new(x, y), Size::new(BUTTON, BUTTON));
        let side = IconSize::L as i32;
        frame.icon(icon, IconSize::L, button.top_left + Point::new((BUTTON as i32 - side) / 2, (BUTTON as i32 - side) / 2), INK);
        frame.tappable(button, Action::Step(which, step));
    }
    let field_x = left + BUTTON as i32 + GAP;
    let (big, unit) = (&text::BOLD_38, &text::REGULAR_30);
    let gap = if unit_gap(sp.unit).is_empty() { 0 } else { 10 };
    let width = big.width(number) + gap + unit.width(sp.unit);
    let x = field_x + (FIELD as i32 - width) / 2;
    frame.text(big, number, Point::new(x, y + (BUTTON as i32 - big.line_height()) / 2), FIELD, Align::Left, INK);
    let ux = x + big.width(number) + gap;
    frame.text(unit, sp.unit, Point::new(ux, y + (BUTTON as i32 - unit.line_height()) / 2 + 4), FIELD, Align::Left, INK);
    let underline = Rectangle::new(Point::new(field_x, y + BUTTON as i32 - 2), Size::new(FIELD, 2));
    frame.paint(|t| t.fill_solid(&underline, INK));
    let note = &text::REGULAR_26;
    let note_area = frame.take(16 + note.line_height() as u32);
    let width = SCREEN_SIZE.width - 64;
    frame.text(note, sp.note, Point::new(32, note_area.top_left.y + 16), width, Align::Center, INK);
}

/// Two sample paragraphs in the reader's font, size and layout settings,
/// so indent and paragraph spacing show, inset by the side margins scaled
/// to the box. `gray`: force anti-aliasing on or off; `None` keeps the
/// engine's setting.
fn preview<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, engine: Option<&FontEngine>, settings: &Settings, gray: Option<bool>) {
    let Some(engine) = engine else { return };
    let scale = |px: u32| px * area.size.width / SCREEN_SIZE.width;
    let (left, right) = (scale(settings.margins.left), scale(settings.margins.right));
    let area = Rectangle::new(area.top_left + Point::new(left as i32, 0), Size::new(area.size.width.saturating_sub(left + right), area.size.height));
    // Only drawing needs the layout, not hit-testing.
    frame.paint(|t| {
        let mut b = DocBuilder::new();
        for text in s::PREVIEW_PARAGRAPHS {
            b.start_block(Block::default());
            b.push_text(text);
        }
        let doc = b.finish();
        let laid = layout::layout(&doc, engine, settings, area.size);
        let was = engine.gray();
        engine.set_gray(gray.unwrap_or(was));
        let result = layout::draw_page(&doc, &laid, 0, engine, settings, area, t);
        engine.set_gray(was);
        result
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixteenths_print_short() {
        let show = |v, signed| {
            let mut b = Buf::<16>::new();
            sixteenths(&mut b, v, signed);
            alloc::string::String::from(b.as_str())
        };
        assert_eq!(show(0, false), "0");
        assert_eq!(show(4, false), "0.25");
        assert_eq!(show(8, false), "0.5");
        assert_eq!(show(24, false), "1.5");
        assert_eq!(show(4, true), "+0.25");
        assert_eq!(show(-16, true), "-1");
        assert_eq!(show(0, true), "0");
    }
}
