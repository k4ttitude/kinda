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

pub fn build<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, page: u8) {
    strip(frame, true);
    frame.header(s::STATUS_BAR, true);
    let inner = frame.preview();
    preview(frame, inner);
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

/// Sample text with the status bar under it, as the engine renders the
/// default config. Until the engine is written, says so instead.
fn preview<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle) {
    let body = &text::REGULAR_26;
    let left = area.top_left.x;
    let width = area.size.width;
    if !statusbar::IMPLEMENTED {
        let mut y = area.top_left.y;
        for (font, message) in [(body, s::ENGINE_TODO), (&text::REGULAR_22, s::ENGINE_TODO_HINT)] {
            for line in font.wrap(message, width as i32, 3) {
                frame.text(font, line, Point::new(left, y), width, Align::Left, INK);
                y += font.line_height();
            }
            y += 8;
        }
        return;
    }
    // Parsing and rendering only matter when drawing, not when hit-testing.
    frame.paint(|t| {
        let config = match statusbar::DEFAULT.parse::<statusbar::Config>() {
            Ok(config) => config,
            Err(e) => {
                let mut msg = text::Buf::<160>::new();
                // A cut-off message still helps.
                let _ = core::fmt::write(&mut msg, format_args!("{e}"));
                body.draw_line(t, s::ENGINE_ERROR, Point::new(left, area.top_left.y + body.baseline()), width, Align::Left, INK)?;
                let y = area.top_left.y + body.line_height() + body.baseline();
                return body.draw_line(t, msg.as_str(), Point::new(left, y), width, Align::Left, INK);
            }
        };
        let rendered = config.render(&sample::READER);
        let font = match rendered.text_size {
            statusbar::TextSize::Small => &text::REGULAR_20,
            statusbar::TextSize::Medium => &text::REGULAR_22,
            statusbar::TextSize::Large => &text::REGULAR_26,
        };
        let mut y = area.top_left.y;
        if let Some(bar) = &rendered.top {
            draw_bar(t, font, bar, rendered.separators, left, width, y)?;
            y += font.line_height() + 8;
        }
        let bar_height = rendered.bottom.as_ref().map_or(0, |_| font.line_height() + 8);
        let progress_height = rendered.progress.map_or(0, |p| p.thickness.pixels() as i32 + 8);
        let text_bottom = area.top_left.y + area.size.height as i32 - bar_height - progress_height;
        for line in body.wrap(sample::PREVIEW_TEXT, width as i32, 8) {
            if y + body.line_height() > text_bottom {
                break;
            }
            body.draw_line(t, line, Point::new(left, y + body.baseline()), width, Align::Left, INK)?;
            y += body.line_height();
        }
        let mut y = text_bottom;
        if let Some(bar) = &rendered.bottom {
            draw_bar(t, font, bar, rendered.separators, left, width, y + 8)?;
            y += bar_height;
        }
        if let Some(progress) = rendered.progress {
            let w = (width as f32 * progress.fraction.clamp(0.0, 1.0)) as u32;
            t.fill_solid(&Rectangle::new(Point::new(left, y + 4), Size::new(w, progress.thickness.pixels())), INK)?;
        }
        Ok(())
    });
}

/// One status bar line: left and right slots share the room left by the
/// center slot and are cut with an ellipsis; separators between filled slots.
pub(super) fn draw_bar<D: DrawTarget<Color = Gray4>>(
    t: &mut D,
    font: &'static Font,
    bar: &statusbar::Bar,
    separators: bool,
    left: i32,
    width: u32,
    top: i32,
) -> Result<(), D::Error> {
    let baseline = top + font.baseline();
    let center_w = slot_width(font, &bar.center);
    let side = (width as i32 - center_w - 2 * 16) / 2;
    draw_slot(t, font, &bar.left, left, side, baseline, Align::Left)?;
    draw_slot(t, font, &bar.center, left + (width as i32 - center_w) / 2, center_w, baseline, Align::Left)?;
    draw_slot(t, font, &bar.right, left + width as i32 - side, side, baseline, Align::Right)?;
    if separators {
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

fn slot_width(font: &Font, slot: &statusbar::Slot) -> i32 {
    slot.0
        .iter()
        .map(|piece| match piece {
            statusbar::Piece::Text(s) => font.width(s),
            statusbar::Piece::BatteryIcon { .. } => IconSize::S as i32,
        })
        .sum()
}

/// A slot's pieces in `left..left + width`. Text past the edge is cut; a
/// slot that doesn't fit at all shows what fits.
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
    let used = slot_width(font, slot).min(width);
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
        }
    }
    Ok(())
}
