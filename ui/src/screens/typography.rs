//! The typography panel in three pages, Text, Layout and Features
//! (`09-typography.html`, `09-typography-2.html`, rearranged), the font list,
//! the stepper screen (`09-typography-size.html`) that sets each number on
//! them, and Ruled Lines (`11-ruled-lines.html`). Only Focus reading still opens a stub.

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
        engine::{DARKNESS_STEP, FontEngine, Hinting, Render},
        layout::{self, Settings, Side},
    },
    ruled::{self, Darkness, Style},
    strings as s,
    view::{self, Control, Frame, Row},
};

/// Height of the panel's preview box. 38 px under `view::PREVIEW` is what
/// the Layout page's seven rows overflowed by: they now end exactly where
/// the pager starts. At the default size the box shows three lines of sample
/// text where the steppers' shows four. The same on all three pages, so the
/// box doesn't change height as the pages turn.
const PANEL_PREVIEW: u32 = view::PREVIEW - 38;

pub fn panel<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings, page: u8) {
    strip(frame, false);
    frame.header(s::TYPOGRAPHY, true);
    let inner = frame.preview_of(PANEL_PREVIEW);
    // A new screen comes with a full update, so the preview may be gray.
    preview(frame, inner, engine, settings, Preview::AsSet, None);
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
            value_row(frame, Stepped::Weight, settings, render, true);
            // Darkness only shows in gray edges, so its row is there only
            // while anti-aliasing is on; off, the toggle ends the page.
            let row = frame.setting(s::ANTI_ALIASING, Control::Toggle(render.antialias), render.antialias);
            frame.tappable(row, Action::SetAntiAlias(!render.antialias));
            if render.antialias {
                value_row(frame, Stepped::Darkness, settings, render, false);
            }
        }
        1 => {
            frame.group(s::LAYOUT, None);
            // Alignment leads: it's the one of these changed most.
            frame.choice(s::ALIGNMENT, &s::ALIGNMENTS, usize::from(settings.justify), &[Action::SetJustify(false), Action::SetJustify(true)], true);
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
            frame.row(&Row::link(s::RULED_LINES, open(Screen::RuledLines)), true);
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
    preview: Preview,
}

/// How a screen draws its sample text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preview {
    /// As the Anti-aliasing setting says, so the sample looks like the
    /// book's page: grays when it's on, black and white when it's off.
    /// Darkness and weight need it, since they only show in the edges.
    AsSet,
    /// Black and white whatever the setting: the steppers that move text
    /// update the panel the fast way, which shows no grays.
    Fast,
}

fn spec(which: Stepped) -> Spec {
    let plain = |title, unit, note, by| Spec { title, unit, note, by, preview: Preview::Fast };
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
        // Its row is only there while anti-aliasing is on, so "as set" is
        // a gray preview.
        // The step is 10: it fits an `i8`.
        Stepped::Darkness => Spec { title: s::TEXT_DARKNESS, unit: s::PERCENT_SIGN, note: s::DARKNESS_NOTE, by: DARKNESS_STEP as i8, preview: Preview::AsSet },
        Stepped::Weight => Spec { title: s::TEXT_WEIGHT, unit: s::PX, note: s::WEIGHT_NOTE, by: 4, preview: Preview::AsSet },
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
    let value = row_value(which, settings, render);
    frame.row(&Row::link(spec(which).title, open(Screen::Step(which))).value(value.as_str()), divider);
}

/// What `which`'s panel row shows on the right: "32 px", "50%".
fn row_value(which: Stepped, settings: &Settings, render: Render) -> Buf<16> {
    let sp = spec(which);
    let mut value = number(which, settings, render);
    // Short: fits.
    value.write_cut(format_args!("{}{}", unit_gap(sp.unit), sp.unit));
    value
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
    preview(frame, inner, engine, settings, sp.preview, None);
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

/// The Ruled Lines settings, from Typography and the reader menu: a sample
/// with the rules, then a row for each setting. The rows stay when the rules
/// are off, so a tap never lands on a row the panel hasn't shown yet.
pub fn ruled_lines<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings, ruled: &ruled::Settings) {
    strip(frame, false);
    frame.header(s::RULED_LINES, true);
    let inner = frame.preview();
    preview(frame, inner, engine, settings, Preview::AsSet, Some(ruled));
    let ruled = *ruled;
    let row = frame.setting(s::RULED_LINES, Control::Toggle(ruled.on), true);
    frame.tappable(row, Action::SetRuled(ruled::Settings { on: !ruled.on, ..ruled }));

    let styles = [Style::Solid, Style::Dashed, Style::Dotted];
    let on = styles.iter().position(|&style| style == ruled.style).unwrap_or(0);
    frame.choice(s::RULE_STYLE, &s::RULE_STYLES, on, &styles.map(|style| Action::SetRuled(ruled::Settings { style, ..ruled })), true);

    let thicknesses = [1, 2, 3];
    let on = thicknesses.iter().position(|&px| px == ruled.thickness).unwrap_or(0);
    frame.choice(s::RULE_THICKNESS, &s::RULE_THICKNESSES, on, &thicknesses.map(|thickness| Action::SetRuled(ruled::Settings { thickness, ..ruled })), true);

    let grays = [Darkness::Black, Darkness::Gray(ruled::DARK), Darkness::Gray(ruled::LIGHT)];
    let on = grays.iter().position(|&darkness| darkness == ruled.darkness).unwrap_or(0);
    frame.choice(s::RULE_DARKNESS, &s::RULE_DARKNESSES, on, &grays.map(|darkness| Action::SetRuled(ruled::Settings { darkness, ..ruled })), true);

    let row = frame.setting(s::FILL_TO_BOTTOM, Control::Toggle(ruled.to_bottom), false);
    frame.tappable(row, Action::SetRuled(ruled::Settings { to_bottom: !ruled.to_bottom, ..ruled }));
}

/// Two sample paragraphs in the reader's font, size and layout settings,
/// so indent and paragraph spacing show, inset by the side margins scaled
/// to the box. `ruled` draws Ruled Lines too, on the screen that sets them.
fn preview<D: DrawTarget<Color = Gray4>>(
    frame: &mut Frame<'_, D>,
    area: Rectangle,
    engine: Option<&FontEngine>,
    settings: &Settings,
    how: Preview,
    ruled: Option<&ruled::Settings>,
) {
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
        let text = |t: &mut D| layout::draw_page(&doc, &laid, 0, engine, settings, area, t);
        let mut draw = || match ruled {
            Some(ruled) => ruled::draw_with_text(laid.line_boxes(0, area), ruled, area, t, text),
            None => text(t),
        };
        match how {
            Preview::AsSet => draw(),
            Preview::Fast => engine.in_black_and_white(draw),
        }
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

    #[test]
    fn darkness_shows_its_percentage() {
        use alloc::string::String;
        let settings = Settings::default();
        let row = |darkness| String::from(row_value(Stepped::Darkness, &settings, Render { darkness, ..Render::default() }).as_str());
        assert_eq!([row(0), row(50), row(100)], ["0%", "50%", "100%"]);
        let sp = spec(Stepped::Darkness);
        assert_eq!((sp.title, sp.unit, sp.by), ("Text darkness", "%", 10));
    }

    #[test]
    fn every_stepper_note_fits_its_line() {
        // The note is one centered line; a longer one would be cut.
        let width = (SCREEN_SIZE.width - 64) as i32;
        let all = [Stepped::Size, Stepped::LineSpacing, Stepped::ParagraphSpacing, Stepped::Indent, Stepped::Darkness, Stepped::Weight];
        for which in all.into_iter().chain(Side::ALL.map(Stepped::Margin)) {
            let note = spec(which).note;
            assert!(text::REGULAR_26.width(note) <= width, "{note:?} is {} px wide", text::REGULAR_26.width(note));
        }
    }

    type Taps = alloc::vec::Vec<(Action, core::ops::Range<i32>)>;

    /// What a tap at `x` does down panel page `page`: each action with the
    /// rows (y) it covers, top to bottom.
    fn page_taps(page: u8, x: i32, antialias: bool) -> Taps {
        let engine = FontEngine::builtin();
        engine.set_render(Render { antialias, ..Render::default() });
        let mut runs = Taps::new();
        for y in 0..SCREEN_SIZE.height as i32 {
            let mut frame = Frame::hit_test(Point::new(x, y));
            panel(&mut frame, Some(&engine), &Settings::default(), page);
            let Some(action) = frame.hit() else { continue };
            match runs.last_mut() {
                Some((last, rows)) if *last == action && rows.end == y => rows.end = y + 1,
                _ => runs.push((action, y..y + 1)),
            }
        }
        runs
    }

    /// `taps` are 96 px rows that touch, one after the other.
    fn stacked(taps: &[(Action, core::ops::Range<i32>)]) -> bool {
        taps.iter().all(|(_, rows)| rows.len() == 96) && taps.windows(2).all(|w| w[0].1.end == w[1].1.start)
    }

    /// Where the pager's 96 px start: rows must end by here.
    const PAGER_TOP: i32 = view::SAFE.top_left.y + view::SAFE.size.height as i32 - 96;
    /// A column inside the row labels, left of every control.
    const LABELS: i32 = 200;

    fn step(which: Stepped) -> Action {
        open(Screen::Step(which))
    }

    fn actions(taps: &[(Action, core::ops::Range<i32>)]) -> alloc::vec::Vec<Action> {
        taps.iter().map(|(action, _)| *action).collect()
    }

    #[test]
    fn the_text_page_ends_with_anti_aliasing_and_darkness() {
        let on = page_taps(0, LABELS, true);
        let above = [open(Screen::Fonts { page: 0 }), step(Stepped::Size), step(Stepped::LineSpacing), step(Stepped::Weight)];
        assert_eq!(actions(&on), [&above[..], &[Action::SetAntiAlias(false), step(Stepped::Darkness)]].concat());
        assert!(stacked(&on), "{on:?}");
        assert!(on[5].1.end <= PAGER_TOP);
        // Off: the toggle is the last row, in the same place, and nothing
        // under it takes a tap.
        let off = page_taps(0, LABELS, false);
        assert_eq!(actions(&off), [&above[..], &[Action::SetAntiAlias(true)]].concat());
        // The switch itself, at the right margin, flips it too, in both states.
        let switch = view::LEFT + view::CONTENT_WIDTH as i32 - 20;
        for (antialias, taps) in [(true, &on), (false, &off)] {
            let at_switch = page_taps(0, switch, antialias);
            let toggle = at_switch.iter().find(|(action, _)| *action == Action::SetAntiAlias(!antialias));
            assert_eq!(toggle.map(|(_, rows)| rows), Some(&taps[4].1), "anti-aliasing {antialias}");
        }
        assert_eq!(off[..5].iter().map(|(_, rows)| rows.clone()).collect::<alloc::vec::Vec<_>>(), on[..5].iter().map(|(_, rows)| rows.clone()).collect::<alloc::vec::Vec<_>>());
    }

    #[test]
    fn the_layout_page_starts_with_alignment_and_fits_seven_rows() {
        let labels = page_taps(1, LABELS, true);
        let rows = [Stepped::ParagraphSpacing, Stepped::Indent].into_iter().chain(Side::ALL.map(Stepped::Margin)).map(step);
        assert_eq!(actions(&labels), rows.collect::<alloc::vec::Vec<_>>());
        assert!(stacked(&labels), "{labels:?}");
        assert!(labels[5].1.end <= PAGER_TOP, "the seventh row ends above the pager: {:?}", labels[5].1);
        // Alignment is the row right above them: its label takes no tap, its
        // two buttons do. The last button is at the right margin.
        let right = page_taps(1, view::LEFT + view::CONTENT_WIDTH as i32 - 40, true);
        assert_eq!(right[0].0, Action::SetJustify(true));
        let alignment = right[0].1.clone();
        assert!(alignment.start >= labels[0].1.start - 96 && alignment.end <= labels[0].1.start, "{alignment:?} above {:?}", labels[0].1);
        // The page is the same with anti-aliasing off.
        assert_eq!(page_taps(1, LABELS, false), labels);
    }

    /// Counts the black and the gray pixels drawn (paper isn't counted).
    #[derive(Default)]
    struct Ink {
        black: u32,
        gray: u32,
    }

    impl OriginDimensions for Ink {
        fn size(&self) -> Size {
            SCREEN_SIZE
        }
    }

    impl DrawTarget for Ink {
        type Color = Gray4;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
            for Pixel(_, color) in pixels {
                match color.luma() {
                    0 => self.black += 1,
                    15 => {}
                    _ => self.gray += 1,
                }
            }
            Ok(())
        }
    }

    /// The ink in the sample text of `which`'s stepper screen.
    fn preview_ink(which: Stepped, antialias: bool) -> Ink {
        let engine = FontEngine::builtin();
        engine.set_render(Render { antialias, ..Render::default() });
        let mut ink = Ink::default();
        let mut frame = Frame::draw(&mut ink);
        let area = Rectangle::new(Point::new(40, 200), Size::new(600, 240));
        preview(&mut frame, area, Some(&engine), &Settings::default(), spec(which).preview, None);
        ink
    }

    #[test]
    fn previews_follow_anti_aliasing_where_it_shows() {
        // Darkness and weight show the sample as the book will look.
        for which in [Stepped::Darkness, Stepped::Weight] {
            let on = preview_ink(which, true);
            assert!(on.black > 0 && on.gray > 0, "{which:?} on: grays");
            let off = preview_ink(which, false);
            assert!(off.black > 0 && off.gray == 0, "{which:?} off: black and white only");
        }
        // The others update the fast way: black and white even when it's on.
        let size = preview_ink(Stepped::Size, true);
        assert!(size.black > 0 && size.gray == 0);
    }
}
