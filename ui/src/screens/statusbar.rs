//! Status bar settings (`10-statusbar*.html`), under a live preview drawn
//! by exercise 1's engine: a page for each bar, a slot's list of items, one
//! item (moved, removed or restyled), and the items a slot can still take.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{foot_note, open, strip};
use crate::{
    gfx::{
        self, INK, Icon, IconSize,
        text::{self, Align, Font},
    },
    nav::{Action, Screen},
    placeholder as sample, power,
    statusbar::{self, Config, Edge, Edit, Item, MAX_SLOT_ITEMS, MaxWidth, Place, ProgressBarStyle, SlotId, TextSize, Thickness, Toward},
    strings as s,
    view::{Control, Frame, Row},
};

#[cfg(test)]
mod battery_tests;
#[cfg(test)]
mod center_tests;

/// The status bar settings' pages: the top bar, then the bottom one.
pub const PAGES: u8 = 2;

/// Rows on a page of the item picker (96 px rows between the header and the
/// pager).
const PICK_ROWS: usize = 10;

/// Bytes for a slot's items as one line, more than the widest value column
/// shows. Longer ones are cut.
const SUMMARY_BYTES: usize = 192;

/// One bar's settings and slots.
pub fn bar<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, config: &Config, page: u8) {
    let (edge, title) = if page == 0 { (Edge::Top, s::TOP_BAR) } else { (Edge::Bottom, s::BOTTOM_BAR) };
    let bar = config.bar(edge);
    strip(frame, false);
    frame.header(s::STATUS_BAR, true);
    preview(frame, config);
    frame.pager(u16::from(page), u16::from(PAGES));
    frame.group(title, None);
    let row = frame.setting(s::SHOW_BAR, Control::Toggle(bar.shown()), true);
    frame.tappable(row, Action::EditBar(Edit::Shown(edge, !bar.shown())));
    let sizes = [TextSize::Small, TextSize::Medium, TextSize::Large];
    let on = sizes.iter().position(|&size| size == bar.text_size()).unwrap_or(0);
    frame.choice(s::TEXT_SIZE, &s::SIZES, on, &sizes.map(|size| Action::EditBar(Edit::TextSize(edge, size))), true);
    let row = frame.setting(s::SEPARATORS, Control::Toggle(bar.separators()), true);
    frame.tappable(row, Action::EditBar(Edit::Separators(edge, !bar.separators())));
    for place in Place::ALL {
        let summary = summary(bar.items(place));
        let row = Row::link(place_label(place), open(Screen::StatusSlot(SlotId { edge, place }))).long_value(summary.as_str());
        frame.row(&row, place != Place::Right);
    }
}

/// A slot's items in order, each opening its own screen, and a row to add
/// one while the slot has room.
pub fn slot<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, config: &Config, slot: SlotId) {
    strip(frame, false);
    frame.header(slot_label(slot), true);
    preview(frame, config);
    let items = config.items(slot);
    let room = items.len() < MAX_SLOT_ITEMS;
    // `zip` counts the items in u8: a slot holds at most `MAX_SLOT_ITEMS`.
    for (index, &item) in (0u8..).zip(items) {
        let row = Row::link(item_label(item), open(Screen::StatusItem { slot, index }));
        frame.row(&row, room || usize::from(index) + 1 < items.len());
    }
    if room {
        frame.row(&Row::act(s::ADD_ITEM, Action::Open(Screen::StatusAdd { slot, page: 0 })).lead(Icon::Plus), false);
    } else {
        foot_note(frame, s::SLOT_FULL_NOTE);
    }
}

/// One item of a slot: a progress bar's style, then where it goes. Nothing
/// under the preview if the slot has no such item.
pub fn item<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, config: &Config, slot: SlotId, index: u8) {
    let items = config.items(slot);
    let item = items.get(usize::from(index)).copied();
    strip(frame, false);
    frame.header(item.map_or(slot_label(slot), item_label), true);
    preview(frame, config);
    let Some(item) = item else { return };
    if let Item::ProgressBar(style) = item {
        let restyle = |style| Action::EditBar(Edit::Style(slot, index, style));
        let all = [Thickness::Thin, Thickness::Normal, Thickness::Thick];
        let on = all.iter().position(|&t| t == style.thickness()).unwrap_or(0);
        frame.choice(s::THICKNESS, &s::THICKNESSES, on, &all.map(|t| restyle(style.with_thickness(t))), true);
        let row = frame.setting(s::TRACK, Control::Toggle(style.track()), true);
        frame.tappable(row, restyle(style.with_track(!style.track())));
        frame.row(&Row::link(s::MAX_WIDTH, open(Screen::StatusWidth { slot, index })).value(style.max_width().label()), true);
        foot_note(frame, s::TRACK_NOTE);
    }
    if items.len() > 1 {
        let last = usize::from(index) + 1 == items.len();
        for (label, toward, end) in [(s::MOVE_LEFT, Toward::Left, index == 0), (s::MOVE_RIGHT, Toward::Right, last)] {
            let row = Row::act(label, Action::EditBar(Edit::Move(slot, index, toward)));
            // At the end the row stays, so nothing under it shifts as the
            // item moves, and says why it does nothing.
            let at_end = if toward == Toward::Left { s::ALREADY_FIRST } else { s::ALREADY_LAST };
            frame.row(&if end { Row { action: None, ..row.value(at_end) } } else { row }, true);
        }
    }
    frame.row(&Row::act(s::REMOVE, Action::EditBar(Edit::Remove(slot, index))), false);
}

/// The widths a progress bar may be held to, the current one checked. A pick
/// goes back to the bar's own screen, whose preview shows it.
pub fn width<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, config: &Config, slot: SlotId, index: u8) {
    strip(frame, false);
    frame.header(s::MAX_WIDTH, true);
    let Some(style) = progress_style(config, slot, index) else { return };
    let rows = MaxWidth::ALL.map(|width| {
        Row::choice(width.label(), Action::EditBar(Edit::Style(slot, index, style.with_max_width(width))), width == style.max_width())
    });
    frame.rows(&rows);
    foot_note(frame, s::MAX_WIDTH_NOTE);
}

/// The style of the item at `index`, if it's a progress bar.
fn progress_style(config: &Config, slot: SlotId, index: u8) -> Option<ProgressBarStyle> {
    config.items(slot).get(usize::from(index)).and_then(|item| if let Item::ProgressBar(style) = item { Some(*style) } else { None })
}

/// The items `slot` can still take. A pick adds it at the end and goes back.
pub fn add<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, config: &Config, slot: SlotId, page: u8) {
    strip(frame, false);
    frame.header(s::ADD_ITEM, true);
    let pages = add_pages(config, slot);
    if pages > 1 {
        frame.pager(u16::from(page), u16::from(pages));
    }
    let mut items = config.offered(slot).skip(usize::from(page) * PICK_ROWS).take(PICK_ROWS).peekable();
    while let Some(item) = items.next() {
        frame.row(&Row::act(item_label(item), Action::EditBar(Edit::Add(slot, item))), items.peek().is_some());
    }
}

/// How many pages `add` has for `slot`.
pub fn add_pages(config: &Config, slot: SlotId) -> u8 {
    // Fits: the engine has 14 items.
    u8::try_from(config.offered(slot).count().div_ceil(PICK_ROWS)).unwrap_or(1).max(1)
}

const fn place_label(place: Place) -> &'static str {
    match place {
        Place::Left => s::LEFT,
        Place::Center => s::CENTER,
        Place::Right => s::RIGHT,
    }
}

const fn slot_label(slot: SlotId) -> &'static str {
    match (slot.edge, slot.place) {
        (Edge::Top, Place::Left) => s::TOP_LEFT,
        (Edge::Top, Place::Center) => s::TOP_CENTER,
        (Edge::Top, Place::Right) => s::TOP_RIGHT,
        (Edge::Bottom, Place::Left) => s::BOTTOM_LEFT,
        (Edge::Bottom, Place::Center) => s::BOTTOM_CENTER,
        (Edge::Bottom, Place::Right) => s::BOTTOM_RIGHT,
    }
}

const fn item_label(item: Item) -> &'static str {
    match item {
        Item::Clock => s::ITEM_CLOCK,
        Item::Date => s::ITEM_DATE,
        Item::Battery => s::ITEM_BATTERY,
        Item::BatteryIcon => s::ITEM_BATTERY_ICON,
        Item::BatteryPercent => s::ITEM_BATTERY_PERCENT,
        Item::BookTitle => s::ITEM_BOOK_TITLE,
        Item::ChapterTitle => s::ITEM_CHAPTER_TITLE,
        Item::PageInChapter => s::ITEM_PAGE_IN_CHAPTER,
        Item::Page => s::ITEM_PAGE,
        Item::BookPercent => s::ITEM_BOOK_PERCENT,
        Item::ChapterPercent => s::ITEM_CHAPTER_PERCENT,
        Item::ChapterTimeLeft => s::ITEM_CHAPTER_TIME_LEFT,
        Item::BookTimeLeft => s::ITEM_BOOK_TIME_LEFT,
        Item::ProgressBar(_) => s::ITEM_PROGRESS_BAR,
    }
}

/// A slot's items on one line, "Book %, Battery %", or "None".
fn summary(items: &[Item]) -> text::Buf<SUMMARY_BYTES> {
    let mut out = text::Buf::new();
    if items.is_empty() {
        out.write_cut(format_args!("{}", s::NONE));
    }
    for (i, &item) in items.iter().enumerate() {
        let comma = if i > 0 { ", " } else { "" };
        out.write_cut(format_args!("{comma}{}", item_label(item)));
    }
    out
}

/// Sample text between the two bars, as the engine renders `config`.
fn preview<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, config: &Config) {
    let area = frame.preview();
    let body = &text::REGULAR_26;
    let left = area.top_left.x;
    let width = area.size.width;
    // Rendering only matters when drawing, not when hit-testing.
    frame.paint(|t| {
        let rendered = config.render(&sample::READER);
        let mut y = area.top_left.y;
        if let Some(bar) = &rendered.top {
            draw_bar(t, bar, left, width, y)?;
            y += bar_font(bar.text_size).line_height() + 8;
        }
        let bar_height = rendered.bottom.as_ref().map_or(0, |bar| bar_font(bar.text_size).line_height() + 8);
        let text_bottom = area.top_left.y + area.size.height as i32 - bar_height;
        for line in body.wrap(sample::PREVIEW_TEXT, width as i32, 8) {
            if y + body.line_height() > text_bottom {
                break;
            }
            body.draw_line(t, line, Point::new(left, y + body.baseline()), width, Align::Left, INK)?;
            y += body.line_height();
        }
        if let Some(bar) = &rendered.bottom {
            draw_bar(t, bar, left, width, text_bottom + 8)?;
        }
        Ok(())
    });
}

/// The font for a bar's text size.
pub(super) fn bar_font(size: statusbar::TextSize) -> &'static Font {
    match size {
        statusbar::TextSize::Small => &text::REGULAR_20,
        statusbar::TextSize::Medium => &text::REGULAR_22,
        statusbar::TextSize::Large => &text::REGULAR_26,
    }
}

/// The room a side slot with a progress bar keeps for that bar when the
/// center slot is long. A bar held to 60% of its slot still shows 72 px.
const MIN_BAR_PX: i32 = 120;
/// Between the center slot and each side slot.
const SLOT_GAP_PX: i32 = 16;

/// The center slot's width: its natural one, cut short where a long title
/// would push the side slots out. Both sides keep room for the wider one,
/// because the center stays centered, but at most a quarter of the bar: a
/// long title at the side is cut instead of the center.
fn center_width(font: &Font, bar: &statusbar::Bar, width: i32) -> i32 {
    let need = |slot| {
        let (natural, bars) = measure(font, slot);
        natural.saturating_add(bars.saturating_mul(MIN_BAR_PX))
    };
    let side = need(&bar.left).max(need(&bar.right)).min(width / 4);
    slot_width(font, &bar.center).min(width - 2 * (side + SLOT_GAP_PX)).max(0)
}

/// One status bar line, in the bar's own font: left and right slots share
/// the room left by the center slot (`center_width`); every slot is cut with
/// an ellipsis;
/// separators between filled slots when the bar has them on.
pub(super) fn draw_bar<D: DrawTarget<Color = Gray4>>(
    t: &mut D,
    bar: &statusbar::Bar,
    left: i32,
    width: u32,
    top: i32,
) -> Result<(), D::Error> {
    let font = bar_font(bar.text_size);
    let baseline = top + font.baseline();
    let center_w = center_width(font, bar, width as i32);
    let side = (width as i32 - center_w) / 2 - SLOT_GAP_PX;
    draw_slot(t, font, &bar.left, left, side, baseline, Align::Left)?;
    draw_slot(t, font, &bar.center, left + (width as i32 - center_w) / 2, center_w, baseline, Align::Left)?;
    draw_slot(t, font, &bar.right, left + width as i32 - side, side, baseline, Align::Right)?;
    if bar.separators {
        let filled = [!bar.left.0.is_empty(), !bar.center.0.is_empty(), !bar.right.0.is_empty()];
        let xs = [left + side + 8, left + width as i32 - side - 8];
        for (i, x) in xs.into_iter().enumerate() {
            if filled[i] && filled[i + 1..].iter().any(|&f| f) {
                t.fill_solid(&Rectangle::new(Point::new(x, top + 4), Size::new(1, font.line_height() as u32 - 8)), INK)?;
            }
        }
    }
    Ok(())
}

/// A slot's natural width: its text and icons. A progress bar has none; it
/// takes what's left when the slot is drawn.
fn slot_width(font: &Font, slot: &statusbar::Slot) -> i32 {
    measure(font, slot).0
}

/// A slot's natural width, and how many progress bars share what's left.
fn measure(font: &Font, slot: &statusbar::Slot) -> (i32, i32) {
    slot.0.iter().fold((0, 0), |(width, bars), piece| match piece {
        statusbar::Piece::Text(s) => (width + font.width(s), bars),
        statusbar::Piece::BatteryIcon { .. } => (width + IconSize::S as i32, bars),
        statusbar::Piece::Progress { .. } | statusbar::Piece::CappedProgress { .. } => (width, bars + 1),
    })
}

/// How wide a progress bar piece draws in a slot `slot_px` wide, given its
/// `share` of the room the other pieces leave. Other pieces give 0.
fn bar_width(piece: &statusbar::Piece, share: i32, slot_px: i32) -> i32 {
    match piece {
        statusbar::Piece::Progress { .. } => share,
        statusbar::Piece::CappedProgress { max_width, .. } => share.min(max_width.of(slot_px)),
        statusbar::Piece::Text(_) | statusbar::Piece::BatteryIcon { .. } => 0,
    }
}

/// The y the battery icon and the progress bar are centred on: the middle of the digits beside it.
/// Inter's digits are 8/11 of the font size tall.
fn digits_middle(font: &Font, baseline: i32) -> i32 {
    // The cast fits: a font size.
    baseline - font.size as i32 * 4 / 11
}

/// A slot's pieces in `left..left + width`. Text past the edge is cut; a
/// slot that doesn't fit at all shows what fits. Progress bars share the
/// room the other pieces leave, so a slot with one fills `width` (less the
/// remainder when two bars split an odd width), unless its bar is held to a
/// smaller share: then the slot is shorter and keeps to its side.
fn draw_slot<D: DrawTarget<Color = Gray4>>(
    t: &mut D,
    font: &Font,
    slot: &statusbar::Slot,
    left: i32,
    width: i32,
    baseline: i32,
    align: Align,
) -> Result<(), D::Error> {
    if width <= 0 {
        return Ok(());
    }
    let (natural, bars) = measure(font, slot);
    let share = if bars > 0 { (width.saturating_sub(natural) / bars).max(0) } else { 0 };
    // Counting what the bars really take keeps a right-aligned slot flush
    // with its right edge when they leave a remainder.
    let bars_w = slot.0.iter().fold(0i32, |sum, piece| sum.saturating_add(bar_width(piece, share, width)));
    let used = natural.saturating_add(bars_w).min(width);
    let mut x = if align == Align::Right { left + width - used } else { left };
    let end = left + width;
    for piece in &slot.0 {
        match piece {
            statusbar::Piece::Text(s) => {
                let room = (end - x).max(0);
                font.draw_line(t, s, Point::new(x, baseline), room as u32, Align::Left, INK)?;
                x += font.width(s).min(room);
            }
            statusbar::Piece::BatteryIcon { percent, charging } => {
                let side = IconSize::S as i32;
                if x + side <= end {
                    let icon = power::icon(Some(statusbar::Battery { percent: *percent, charging: *charging }));
                    let at = Point::new(x, digits_middle(font, baseline) - side / 2);
                    gfx::icon(t, icon, IconSize::S, at, INK)?;
                }
                x += side;
            }
            statusbar::Piece::Progress { fraction, thickness, track } | statusbar::Piece::CappedProgress { fraction, thickness, track, .. } => {
                let w = bar_width(piece, share, width).min(end - x).max(0);
                let thick = thickness.pixels();
                // The cast fits: at most 8 px.
                let top = digits_middle(font, baseline) - thick as i32 / 2;
                draw_progress(t, Point::new(x, top), w, thick, *fraction, *track)?;
                x += w;
            }
        }
    }
    Ok(())
}

/// A `thick` px bar, `width` wide at `at`: the read part in ink and, with
/// `track`, the rest in the light stroke gray so the bar's length shows at
/// 0%. Without it a bar at 0% draws nothing.
fn draw_progress<D: DrawTarget<Color = Gray4>>(
    t: &mut D,
    at: Point,
    width: i32,
    thick: u32,
    fraction: f32,
    track: bool,
) -> Result<(), D::Error> {
    // `width` is at least 0 and the fraction at most 1, so `read` is in
    // 0..=width. A NaN fraction casts to 0.
    let read = (width as f32 * fraction.clamp(0.0, 1.0)) as i32;
    let rest = width - read;
    t.fill_solid(&Rectangle::new(at, Size::new(read as u32, thick)), INK)?;
    if track {
        t.fill_solid(&Rectangle::new(at + Point::new(read, 0), Size::new(rest as u32, thick)), gfx::STROKE)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec, vec::Vec};

    use super::*;
    use crate::statusbar::{Piece, Slot, Thickness};

    /// Records the rectangles filled in one color; ignores `draw_iter`. The
    /// INK checks assume text and icons draw through `draw_iter` and never
    /// `fill_solid` in INK, true of `Font::draw_line` and `gfx::icon` today.
    struct Fills {
        color: Gray4,
        rects: Vec<Rectangle>,
    }

    impl OriginDimensions for Fills {
        fn size(&self) -> Size {
            Size::new(1000, 1000)
        }
    }

    impl DrawTarget for Fills {
        type Color = Gray4;
        type Error = core::convert::Infallible;

        fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(&mut self, _pixels: I) -> Result<(), Self::Error> {
            Ok(())
        }

        fn fill_solid(&mut self, area: &Rectangle, color: Gray4) -> Result<(), Self::Error> {
            if color == self.color && !area.is_zero_sized() {
                self.rects.push(*area);
            }
            Ok(())
        }
    }

    const FONT: &Font = &text::REGULAR_22;
    const LEFT: i32 = 100;
    const WIDTH: i32 = 200;
    const BASELINE: i32 = 50;

    /// The rectangles `slot` fills in `color`, drawn in `LEFT..LEFT + WIDTH`.
    fn fills(slot: &Slot, align: Align, color: Gray4) -> Vec<Rectangle> {
        let mut t = Fills { color, rects: Vec::new() };
        let Ok(()) = draw_slot(&mut t, FONT, slot, LEFT, WIDTH, BASELINE, align);
        t.rects
    }

    /// The rectangle of a `progress_bar(normal)` piece.
    fn bar(x: i32, width: u32) -> Rectangle {
        thick_bar(x, width, Thickness::Normal)
    }

    fn thick_bar(x: i32, width: u32, thickness: Thickness) -> Rectangle {
        let px = thickness.pixels();
        let top = digits_middle(FONT, BASELINE) - px as i32 / 2;
        Rectangle::new(Point::new(x, top), Size::new(width, px))
    }

    /// A `progress_bar(normal/track)` piece: the track shows where the bar
    /// is and how wide.
    fn progress(fraction: f32) -> Piece {
        Piece::Progress { fraction, thickness: Thickness::Normal, track: true }
    }

    #[test]
    fn a_bar_alone_fills_the_slot() {
        let slot = Slot(vec![progress(0.25)]);
        for align in [Align::Left, Align::Right] {
            assert_eq!(fills(&slot, align, INK), [bar(LEFT, 50)]);
            assert_eq!(fills(&slot, align, gfx::STROKE), [bar(LEFT + 50, 150)]);
        }
    }

    #[test]
    fn a_bar_takes_what_the_text_leaves() {
        let text = " 1%";
        let text_w = FONT.width(text);
        let slot = Slot(vec![progress(1.0), Piece::Text(text.to_string())]);
        // Right aligned too: a slot with a bar is as wide as the slot.
        assert_eq!(fills(&slot, Align::Right, INK), [bar(LEFT, (WIDTH - text_w) as u32)]);
        let slot = Slot(vec![Piece::Text(text.to_string()), progress(0.0)]);
        assert_eq!(fills(&slot, Align::Left, gfx::STROKE), [bar(LEFT + text_w, (WIDTH - text_w) as u32)]);
    }

    /// A `progress_bar(normal/track/<width>)` piece at 0%: all track.
    fn capped(max_width: MaxWidth) -> Piece {
        Piece::CappedProgress { fraction: 0.0, thickness: Thickness::Normal, track: true, max_width }
    }

    #[test]
    fn a_capped_bar_is_a_share_of_the_slot_and_keeps_its_side() {
        for (width, px) in MaxWidth::ALL.into_iter().zip([100, 120, 140, 160, 180, 200]) {
            let slot = Slot(vec![capped(width)]);
            assert_eq!(fills(&slot, Align::Left, gfx::STROKE), [bar(LEFT, px as u32)]);
            assert_eq!(fills(&slot, Align::Right, gfx::STROKE), [bar(LEFT + WIDTH - px, px as u32)]);
        }
        // The read part is a fraction of the shorter bar.
        let half = Slot(vec![Piece::CappedProgress { fraction: 0.5, thickness: Thickness::Thin, track: false, max_width: MaxWidth::Percent60 }]);
        assert_eq!(fills(&half, Align::Left, INK), [thick_bar(LEFT, 60, Thickness::Thin)]);
    }

    #[test]
    fn a_capped_bar_stays_next_to_the_text() {
        let text = " 1%";
        let text_w = FONT.width(text);
        let before = Slot(vec![capped(MaxWidth::Percent50), Piece::Text(text.to_string())]);
        assert_eq!(fills(&before, Align::Right, gfx::STROKE), [bar(LEFT + WIDTH - text_w - 100, 100)]);
        assert_eq!(fills(&before, Align::Left, gfx::STROKE), [bar(LEFT, 100)]);
        let after = Slot(vec![Piece::Text(text.to_string()), capped(MaxWidth::Percent50)]);
        assert_eq!(fills(&after, Align::Left, gfx::STROKE), [bar(LEFT + text_w, 100)]);
        assert_eq!(fills(&after, Align::Right, gfx::STROKE), [bar(LEFT + WIDTH - 100, 100)]);
    }

    #[test]
    fn a_cap_wider_than_the_room_left_changes_nothing() {
        let text = "a chapter title";
        let room = WIDTH - FONT.width(text);
        assert!(room > 0 && room < MaxWidth::Percent90.of(WIDTH));
        let slot = Slot(vec![Piece::Text(text.to_string()), capped(MaxWidth::Percent90)]);
        for align in [Align::Left, Align::Right] {
            assert_eq!(fills(&slot, align, gfx::STROKE), [bar(LEFT + WIDTH - room, room as u32)]);
        }
        // Two bars: each takes the smaller of its half and its own cap.
        let slot = Slot(vec![capped(MaxWidth::Percent60), progress(0.0)]);
        assert_eq!(fills(&slot, Align::Left, gfx::STROKE), [bar(LEFT, 100), bar(LEFT + 100, 100)]);
    }

    #[test]
    fn two_bars_share_the_room() {
        let slot = Slot(vec![progress(0.0), progress(0.0)]);
        assert_eq!(fills(&slot, Align::Left, gfx::STROKE), [bar(LEFT, 100), bar(LEFT + 100, 100)]);
    }

    #[test]
    fn a_bar_before_text_and_the_battery_icon() {
        // `[progress] 1% · [battery] 82%`, right aligned as in the right slot.
        let texts = [" 1% · ", " 82%"];
        let slot = Slot(vec![
            progress(0.0),
            Piece::Text(texts[0].to_string()),
            Piece::BatteryIcon { percent: 82, charging: false },
            Piece::Text(texts[1].to_string()),
        ]);
        let others = FONT.width(texts[0]) + IconSize::S as i32 + FONT.width(texts[1]);
        assert_eq!(fills(&slot, Align::Right, gfx::STROKE), [bar(LEFT, (WIDTH - others) as u32)]);
    }

    #[test]
    fn a_right_aligned_slot_stays_flush_when_two_bars_split_an_odd_width() {
        let text = "1";
        let room = WIDTH - FONT.width(text);
        assert_eq!(room % 2, 1, "the text must leave an odd width");
        let slot = Slot(vec![progress(0.0), progress(0.0), Piece::Text(text.to_string())]);
        let each = room / 2;
        // The text ends on the right edge, so the bars start after the remainder.
        let start = LEFT + room % 2;
        let expected = [bar(start, each as u32), bar(start + each, each as u32)];
        assert_eq!(fills(&slot, Align::Right, gfx::STROKE), expected);
    }

    #[test]
    fn a_bar_is_as_thick_as_its_item_says() {
        for thickness in [Thickness::Thin, Thickness::Normal, Thickness::Thick] {
            let slot = Slot(vec![Piece::Progress { fraction: 0.5, thickness, track: true }]);
            assert_eq!(fills(&slot, Align::Left, INK), [thick_bar(LEFT, 100, thickness)]);
            assert_eq!(fills(&slot, Align::Left, gfx::STROKE), [thick_bar(LEFT + 100, 100, thickness)]);
        }
    }

    #[test]
    fn the_track_is_drawn_only_when_on() {
        let slot = |fraction, track| Slot(vec![Piece::Progress { fraction, thickness: Thickness::Normal, track }]);
        assert_eq!(fills(&slot(0.25, false), Align::Left, INK), [bar(LEFT, 50)]);
        assert_eq!(fills(&slot(0.25, false), Align::Left, gfx::STROKE), []);
        assert_eq!(fills(&slot(0.25, true), Align::Left, gfx::STROKE), [bar(LEFT + 50, 150)]);
        // Without a track a bar at 0% draws nothing at all.
        for color in [INK, gfx::STROKE] {
            assert_eq!(fills(&slot(0.0, false), Align::Left, color), []);
        }
    }

    #[test]
    fn out_of_range_fractions_are_clamped() {
        let slot = |fraction| Slot(vec![progress(fraction)]);
        assert_eq!(fills(&slot(2.0), Align::Left, INK), [bar(LEFT, 200)]);
        assert_eq!(fills(&slot(-1.0), Align::Left, INK), []);
        assert_eq!(fills(&slot(f32::NAN), Align::Left, gfx::STROKE), [bar(LEFT, 200)]);
    }

    #[test]
    fn text_wider_than_the_slot_leaves_no_bar() {
        let long = "a long chapter title that is much wider than two hundred pixels";
        assert!(FONT.width(long) > WIDTH);
        let slot = Slot(vec![Piece::Text(long.to_string()), progress(0.5)]);
        assert_eq!(fills(&slot, Align::Left, INK), []);
        assert_eq!(fills(&slot, Align::Left, gfx::STROKE), []);
    }
}
