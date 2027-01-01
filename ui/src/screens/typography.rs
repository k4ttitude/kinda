//! The typography panel in three tabs, Style, Layout and Features
//! (`09-typography*.html`), whose numbers change in their row, the font
//! list, and Ruled Lines (`11-ruled-lines.html`). Only Focus reading still
//! opens a stub.

use core::fmt::Write as _;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{open, strip};
use crate::{
    SCREEN_SIZE,
    fonts::{self, Family},
    gfx::text::Buf,
    nav::{Action, FONT_ROWS, Screen, Stepped, Stub, get_fonts::lacks_vietnamese},
    reader::{
        doc::{Block, DocBuilder},
        engine::{DARKNESS_STEP, FontEngine, Hinting, Render},
        layout::{self, Settings, Side},
    },
    ruled::{self, Darkness, Style},
    strings as s,
    view::{Control, Frame, Row},
};

/// The panel's tabs.
pub const PAGES: u8 = s::TYPOGRAPHY_TABS.len() as u8;

/// Height of the panel's preview box (`.preview.short`): four lines of
/// sample text at the default size. Seven rows, the most on a tab, then end
/// 48 px above the tabs. The same on every tab, so the box keeps its height.
const PANEL_PREVIEW: u32 = 228;

/// The panel's tab `page`. `chosen` is the number whose row has - and +;
/// `how` draws the sample.
pub fn panel<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings, page: u8, chosen: Option<Stepped>, how: Preview) {
    strip(frame);
    frame.header(s::TYPOGRAPHY, true);
    let inner = frame.preview_of(PANEL_PREVIEW);
    preview(frame, inner, engine, settings, how, None);
    frame.tabs(&s::TYPOGRAPHY_TABS, page);
    let render = engine.map_or(Render::default(), FontEngine::render);
    let number = |frame: &mut Frame<'_, D>, which, divider| number_row(frame, which, chosen == Some(which), settings, render, divider);
    match page {
        0 => {
            let family = engine.map_or(fonts::BUILTIN, FontEngine::family);
            frame.row(&Row::link(s::FONT, open(Screen::Fonts { page: 0 })).value(family), true);
            number(frame, Stepped::Size, true);
            // Line spacing stays here, not under Layout: it's the one I change often.
            number(frame, Stepped::LineSpacing, true);
            number(frame, Stepped::LetterSpacing, true);
            number(frame, Stepped::Weight, true);
            // Darkness only shows in gray edges, so its row is there only
            // while anti-aliasing is on; off, the toggle ends the tab.
            let row = frame.setting(s::ANTI_ALIASING, Control::Toggle(render.antialias), render.antialias);
            frame.tappable(row, Action::SetAntiAlias(!render.antialias));
            if render.antialias {
                number(frame, Stepped::Darkness, false);
            }
        }
        1 => {
            // Alignment leads: it's the one of these changed most.
            frame.choice(s::ALIGNMENT, &s::ALIGNMENTS, usize::from(settings.justify), &[Action::SetJustify(false), Action::SetJustify(true)], true);
            let rows = [Stepped::ParagraphSpacing, Stepped::Indent].into_iter().chain(Side::ALL.map(Stepped::Margin));
            for (i, which) in rows.enumerate() {
                number(frame, which, i < 5);
            }
        }
        _ => {
            // Focus reading isn't built yet: a tap opens the stub that says so.
            let toggles = [
                (s::HYPHENATION, settings.hyphenate, Action::SetHyphenation(!settings.hyphenate)),
                (s::BOOK_FONTS, settings.book_fonts, Action::SetBookFonts(!settings.book_fonts)),
                (s::FOCUS_READING, false, open(Screen::Stub(Stub::TypographyOption))),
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
    strip(frame);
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
            let vietnamese = if lacks_vietnamese(&family.name) { s::FONT_NO_VIETNAMESE } else { "" };
            sub.write_cut(format_args!("{} {}{vietnamese}", family.styles(), s::STYLES))
        }
        let row = Row::choice(&family.name, Action::PickFont((first + i) as u16), family.name == current).sub(sub.as_str());
        frame.row(&row, i + 1 < shown.len());
    }
}

/// How a stepped value reads and steps.
struct Spec {
    title: &'static str,
    unit: &'static str,
    /// What one - or + changes, in the value's units.
    by: i8,
}

/// How the panel draws its sample text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preview {
    /// As the Anti-aliasing setting says, so the sample looks like the
    /// book's page: grays when it's on, black and white when it's off.
    /// Darkness and weight need it, since they only show in the edges.
    #[default]
    AsSet,
    /// Black and white whatever the setting: steps that move text update
    /// the panel the fast way, which shows no grays.
    Fast,
}

const fn spec(which: Stepped) -> Spec {
    let (title, unit, by) = match which {
        Stepped::Size => (s::SIZE, s::PX, 1),
        Stepped::LineSpacing => (s::LINE_SPACING, "", 10),
        Stepped::LetterSpacing => (s::LETTER_SPACING, s::PX, 1),
        Stepped::Margin(Side::Top) => (s::TOP_MARGIN, s::PX, 4),
        Stepped::Margin(Side::Bottom) => (s::BOTTOM_MARGIN, s::PX, 4),
        Stepped::Margin(Side::Left) => (s::LEFT_MARGIN, s::PX, 4),
        Stepped::Margin(Side::Right) => (s::RIGHT_MARGIN, s::PX, 4),
        Stepped::ParagraphSpacing => (s::PARAGRAPH_SPACING, s::LINES, 4),
        // 0.2 em: tenths round-trip through `Settings::indent`'s 1/16 em.
        Stepped::Indent => (s::FIRST_LINE_INDENT, s::EM, 2),
        // The step is 10: it fits an `i8`.
        Stepped::Darkness => (s::TEXT_DARKNESS, s::PERCENT_SIGN, DARKNESS_STEP as i8),
        Stepped::Weight => (s::TEXT_WEIGHT, s::PX, 4),
    };
    Spec { title, unit, by }
}

/// `which`'s current value as a number, without its unit.
fn number(which: Stepped, settings: &Settings, render: Render) -> Buf<16> {
    let mut b = Buf::new();
    // Short numbers: they fit.
    match which {
        Stepped::Size => drop(write!(b, "{}", settings.size)),
        Stepped::LineSpacing => decimal(&mut b, (settings.line_height + 5) / 10),
        Stepped::LetterSpacing => drop(write!(b, "{}", settings.letter_spacing)),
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

/// The row of a number: its value, which a tap puts - and + around, or those
/// if it's `chosen`.
fn number_row<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, which: Stepped, chosen: bool, settings: &Settings, render: Render, divider: bool) {
    let value = row_value(which, settings, render);
    let Spec { title, by, .. } = spec(which);
    if chosen {
        frame.step_row(title, value.as_str(), [Action::Step(which, -by), Action::Step(which, by)], divider);
    } else {
        frame.row(&Row::act(title, Action::Choose(which)).value(value.as_str()), divider);
    }
}

/// What `which`'s panel row shows on the right: "32 px", "50%".
fn row_value(which: Stepped, settings: &Settings, render: Render) -> Buf<16> {
    let sp = spec(which);
    let mut value = number(which, settings, render);
    // Short: fits.
    value.write_cut(format_args!("{}{}", unit_gap(sp.unit), sp.unit));
    value
}

/// The Ruled Lines settings, from Typography and the reader menu: a sample
/// with the rules, then a row for each setting. The rows stay when the rules
/// are off, so a tap never lands on a row the panel hasn't shown yet.
pub fn ruled_lines<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, engine: Option<&FontEngine>, settings: &Settings, ruled: &ruled::Settings) {
    strip(frame);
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
    use crate::{gfx::text, reader::engine, view};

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
    fn every_value_fits_between_minus_and_plus() {
        let room = view::STEP_VALUE as i32;
        let render = |darkness, weight16| Render { darkness, weight16, ..Render::default() };
        let mut texts = alloc::vec::Vec::new();
        for size in engine::SIZES {
            texts.push(row_value(Stepped::Size, &Settings { size, ..Settings::default() }, Render::default()));
        }
        for line_height in layout::LINE_HEIGHTS {
            texts.push(row_value(Stepped::LineSpacing, &Settings { line_height, ..Settings::default() }, Render::default()));
        }
        for paragraph_space in layout::PARAGRAPH_SPACES {
            texts.push(row_value(Stepped::ParagraphSpacing, &Settings { paragraph_space, ..Settings::default() }, Render::default()));
        }
        for tenths in layout::INDENT_TENTHS {
            texts.push(row_value(Stepped::Indent, &Settings { indent: layout::sixteenths(tenths), ..Settings::default() }, Render::default()));
        }
        for px in 0..=200 {
            let mut settings = Settings::default();
            settings.margins.set(Side::Top, px);
            texts.push(row_value(Stepped::Margin(Side::Top), &settings, Render::default()));
        }
        for weight16 in (-16..=32).step_by(4) {
            texts.push(row_value(Stepped::Weight, &Settings::default(), render(100, weight16)));
        }
        texts.push(row_value(Stepped::Darkness, &Settings::default(), render(100, 0)));
        for text in &texts {
            let width = text::REGULAR_26.width(text.as_str());
            assert!(width <= room, "{:?} is {width} px wide", text.as_str());
        }
    }

    #[test]
    fn letter_spacing_shows_its_pixels() {
        for px in layout::LETTER_SPACINGS {
            let value = row_value(Stepped::LetterSpacing, &Settings { letter_spacing: px, ..Settings::default() }, Render::default());
            assert_eq!(value.as_str(), alloc::format!("{px} px"));
            assert!(text::REGULAR_26.width(value.as_str()) <= view::STEP_VALUE as i32);
        }
    }

    type Taps = alloc::vec::Vec<(Action, core::ops::Range<i32>)>;

    /// What a tap at `x` does down panel page `page`: each action with the
    /// rows (y) it covers, top to bottom.
    fn page_taps(page: u8, x: i32, antialias: bool) -> Taps {
        taps_with(page, x, antialias, None)
    }

    /// `page_taps` with `chosen`'s row chosen.
    fn taps_with(page: u8, x: i32, antialias: bool, chosen: Option<Stepped>) -> Taps {
        let engine = FontEngine::builtin();
        engine.set_render(Render { antialias, ..Render::default() });
        let mut runs = Taps::new();
        for y in 0..SCREEN_SIZE.height as i32 {
            let mut frame = Frame::hit_test(Point::new(x, y));
            panel(&mut frame, Some(&engine), &Settings::default(), page, chosen, Preview::AsSet);
            // The tabs have their own tests.
            let Some(action) = frame.hit().filter(|action| !matches!(action, Action::Tab(_))) else { continue };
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

    /// Where the tabs' 96 px start: rows must end by here.
    const TABS_TOP: i32 = view::SAFE.top_left.y + view::SAFE.size.height as i32 - 96;
    /// A column inside the row labels, left of every control.
    const LABELS: i32 = 200;

    fn step(which: Stepped) -> Action {
        Action::Choose(which)
    }

    fn actions(taps: &[(Action, core::ops::Range<i32>)]) -> alloc::vec::Vec<Action> {
        taps.iter().map(|(action, _)| *action).collect()
    }

    #[test]
    fn the_style_tab_ends_with_anti_aliasing_and_darkness() {
        let on = page_taps(0, LABELS, true);
        let above = [open(Screen::Fonts { page: 0 }), step(Stepped::Size), step(Stepped::LineSpacing), step(Stepped::LetterSpacing), step(Stepped::Weight)];
        assert_eq!(actions(&on), [&above[..], &[Action::SetAntiAlias(false), step(Stepped::Darkness)]].concat());
        assert!(stacked(&on), "{on:?}");
        assert!(on[6].1.end <= TABS_TOP);
        // Off: the toggle is the last row, in the same place, and nothing
        // under it takes a tap.
        let off = page_taps(0, LABELS, false);
        assert_eq!(actions(&off), [&above[..], &[Action::SetAntiAlias(true)]].concat());
        // The switch itself, at the right margin, flips it too, in both states.
        let switch = view::LEFT + view::CONTENT_WIDTH as i32 - 20;
        for (antialias, taps) in [(true, &on), (false, &off)] {
            let at_switch = page_taps(0, switch, antialias);
            let toggle = at_switch.iter().find(|(action, _)| *action == Action::SetAntiAlias(!antialias));
            assert_eq!(toggle.map(|(_, rows)| rows), Some(&taps[5].1), "anti-aliasing {antialias}");
        }
        assert_eq!(off[..6].iter().map(|(_, rows)| rows.clone()).collect::<alloc::vec::Vec<_>>(), on[..6].iter().map(|(_, rows)| rows.clone()).collect::<alloc::vec::Vec<_>>());
    }

    #[test]
    fn a_chosen_row_has_minus_and_plus_and_the_others_stay() {
        let layout = [Stepped::ParagraphSpacing, Stepped::Indent].into_iter().chain(Side::ALL.map(Stepped::Margin));
        let style = [Stepped::Size, Stepped::LineSpacing, Stepped::LetterSpacing, Stepped::Weight, Stepped::Darkness];
        for (page, which) in layout.map(|w| (1, w)).chain(style.map(|w| (0, w))) {
            let by = spec(which).by;
            // The + is 88 px wide and ends 8 px from the safe area's edge,
            // the - is as wide, left of the value's 120 px.
            let plus = view::SAFE.top_left.x + view::SAFE.size.width as i32 - 8 - 88;
            let minus = plus - 120 - 88;
            let plain = page_taps(page, LABELS, true);
            let row = plain.iter().find(|(action, _)| *action == Action::Choose(which)).map(|(_, rows)| rows.clone()).expect("listed");
            for (left, delta) in [(minus, -by), (plus, by)] {
                for x in [left, left + 87] {
                    let taps = taps_with(page, x, true, Some(which));
                    let steps: alloc::vec::Vec<_> = taps.iter().filter(|(action, _)| matches!(action, Action::Step(..))).collect();
                    assert_eq!(steps, [&(Action::Step(which, delta), row.clone())], "{which:?} at {x}");
                }
            }
            // Its label and value take no tap; every other row is where it was.
            for x in [LABELS, minus - 1, minus + 88, plus - 1, plus + 88] {
                assert!(!taps_with(page, x, true, Some(which)).iter().any(|(_, rows)| rows.start < row.end && row.start < rows.end), "{which:?} at {x}");
            }
            let others: Taps = plain.into_iter().filter(|(action, _)| *action != Action::Choose(which)).collect();
            assert_eq!(taps_with(page, LABELS, true, Some(which)), others, "{which:?}");
        }
    }

    #[test]
    fn the_layout_tab_starts_with_alignment_and_fits_seven_rows() {
        let labels = page_taps(1, LABELS, true);
        let rows = [Stepped::ParagraphSpacing, Stepped::Indent].into_iter().chain(Side::ALL.map(Stepped::Margin)).map(step);
        assert_eq!(actions(&labels), rows.collect::<alloc::vec::Vec<_>>());
        assert!(stacked(&labels), "{labels:?}");
        assert_eq!(TABS_TOP - labels[5].1.end, 48, "room above the tabs");
        assert!(labels[5].1.end <= TABS_TOP, "the seventh row ends above the tabs: {:?}", labels[5].1);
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

    /// The ink in the panel's sample text, drawn as `how` says.
    fn preview_ink(how: Preview, antialias: bool) -> Ink {
        let engine = FontEngine::builtin();
        engine.set_render(Render { antialias, ..Render::default() });
        let mut ink = Ink::default();
        let mut frame = Frame::draw(&mut ink);
        let area = Rectangle::new(Point::new(40, 200), Size::new(600, 240));
        preview(&mut frame, area, Some(&engine), &Settings::default(), how, None);
        ink
    }

    #[test]
    fn previews_follow_anti_aliasing_where_it_shows() {
        let on = preview_ink(Preview::AsSet, true);
        assert!(on.black > 0 && on.gray > 0, "on: grays");
        let off = preview_ink(Preview::AsSet, false);
        assert!(off.black > 0 && off.gray == 0, "off: black and white only");
        // The fast way: black and white even when it's on. Which steps take
        // it is `Ui`'s to say (`steps_draw_the_preview_fast_or_gray`).
        let fast = preview_ink(Preview::Fast, true);
        assert!(fast.black > 0 && fast.gray == 0);
    }
}
