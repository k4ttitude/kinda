//! Status bar settings (`10-statusbar.html`, `10-statusbar-2.html`): a live
//! preview drawn from exercise 1's engine, and the settings rows. The rows
//! show the default config's values; editing them comes with M2.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{open, strip};
use crate::{
    gfx::{
        self, INK, Icon, IconSize,
        text::{self, Align, Font},
    },
    nav::{Screen, Stub},
    placeholder as sample, statusbar, strings as s,
    view::{Control, Frame, Row},
};

pub fn build<D: DrawTarget<Color = Gray4>>(
    frame: &mut Frame<'_, D>,
    config: Result<&statusbar::Config, &statusbar::ParseError>,
    page: u8,
) {
    strip(frame, true);
    frame.header(s::STATUS_BAR, true);
    let inner = frame.preview();
    preview(frame, inner, config);
    let edit = open(Screen::Stub(Stub::StatusBarOption));
    if page == 0 {
        frame.row(&Row::link(s::POSITION, edit).value(sample::STATUS_POSITION), true);
        frame.setting(s::TEXT_SIZE, Control::Seg { options: &s::SIZES, on: 1 }, true);
        frame.row(&Row::link(s::PROGRESS_BAR, edit).value(sample::STATUS_PROGRESS), true);
        frame.setting(s::SEPARATORS, Control::Toggle(false), false);
    } else {
        let labels = [s::TOP_LEFT, s::TOP_CENTER, s::TOP_RIGHT, s::BOTTOM_LEFT, s::BOTTOM_CENTER, s::BOTTOM_RIGHT];
        let rows = core::array::from_fn::<_, 6, _>(|i| Row::link(labels[i], edit).value(sample::STATUS_SLOTS[i]));
        frame.rows(&rows);
    }
    frame.pager(u16::from(page), 2);
}

/// Sample text with the status bar under it, as the engine renders
/// `config`. Without the engine, says so instead.
fn preview<D: DrawTarget<Color = Gray4>>(
    frame: &mut Frame<'_, D>,
    area: Rectangle,
    config: Result<&statusbar::Config, &statusbar::ParseError>,
) {
    let body = &text::REGULAR_26;
    let left = area.top_left.x;
    let width = area.size.width;
    if !statusbar::IMPLEMENTED {
        let mut y = area.top_left.y;
        for line in body.wrap(s::ENGINE_TODO, width as i32, 3) {
            frame.text(body, line, Point::new(left, y), width, Align::Left, INK);
            y += body.line_height();
        }
        return;
    }
    // Rendering only matters when drawing, not when hit-testing.
    frame.paint(|t| {
        let config = match config {
            Ok(config) => config,
            Err(e) => {
                let mut msg = text::Buf::<160>::new();
                // A cut-off message still helps.
                msg.write_cut(format_args!("{e}"));
                body.draw_line(t, s::ENGINE_ERROR, Point::new(left, area.top_left.y + body.baseline()), width, Align::Left, INK)?;
                let y = area.top_left.y + body.line_height() + body.baseline();
                return body.draw_line(t, msg.as_str(), Point::new(left, y), width, Align::Left, INK);
            }
        };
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

/// One status bar line, in the bar's own font: left and right slots share
/// the room left by the center slot and are cut with an ellipsis;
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
    let center_w = slot_width(font, &bar.center);
    let side = (width as i32 - center_w - 2 * 16) / 2;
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
        statusbar::Piece::Progress { .. } => (width, bars + 1),
    })
}

/// A slot's pieces in `left..left + width`. Text past the edge is cut; a
/// slot that doesn't fit at all shows what fits. Progress bars share the
/// room the other pieces leave, so a slot with one fills `width` (less the
/// remainder when two bars split an odd width).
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
    let bar_w = if bars > 0 { (width.saturating_sub(natural) / bars).max(0) } else { 0 };
    // Counting what the bars really take keeps a right-aligned slot flush
    // with its right edge when the split leaves a remainder.
    let used = natural.saturating_add(bar_w.saturating_mul(bars)).min(width);
    let mut x = if align == Align::Right { left + width - used } else { left };
    let end = left + width;
    for piece in &slot.0 {
        match piece {
            statusbar::Piece::Text(s) => {
                let room = (end - x).max(0);
                font.draw_line(t, s, Point::new(x, baseline), room as u32, Align::Left, INK)?;
                x += font.width(s).min(room);
            }
            statusbar::Piece::BatteryIcon { charging, .. } => {
                let side = IconSize::S as i32;
                if x + side <= end {
                    let icon = if *charging { Icon::BatteryCharging } else { Icon::Battery };
                    let at = Point::new(x, baseline - font.size as i32 * 3 / 4 - (side - font.size as i32) / 2);
                    gfx::icon(t, icon, IconSize::S, at, INK)?;
                }
                x += side;
            }
            statusbar::Piece::Progress { fraction, thickness, track } => {
                let w = bar_w.min(end - x).max(0);
                let thick = thickness.pixels();
                // Centred where the battery icon is centred: a quarter of the
                // font size above the baseline.
                // Both casts fit: a font size and at most 8 px.
                let top = baseline - font.size as i32 / 4 - thick as i32 / 2;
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
        let top = BASELINE - FONT.size as i32 / 4 - px as i32 / 2;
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
