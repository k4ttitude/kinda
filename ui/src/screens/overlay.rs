//! What appears over any screen: the low battery dialog
//! (`19-low-battery.html`), the charging toast (`19-charging.html`) and the
//! frontlight pull-down (`18-frontlight.html`).
//!
//! Overlay shapes are black and white only, with a 2 px black frame on
//! dialogs (design rule 3). Their text and icons have gray edges, which the
//! tap update draws.


use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use crate::{
    SCREEN_SIZE,
    gfx::{
        self, INK, Icon, IconSize, PAPER,
        text::{self, Align, Buf},
    },
    light::{Light, STEP},
    nav::{Action, Overlay},
    strings as s,
    view::{Frame, RADIUS},
};

/// Sizes from `design/kinda.css` (`.dialog`, `.toast`, `.btn`).
const SIDE: i32 = 40;
const DIALOG_TOP: i32 = 380;
const DIALOG_PAD: i32 = 32;
const GAP: i32 = 24;
const LINE: u32 = 2;
const BUTTON: i32 = 60;
const TOAST_BOTTOM: i32 = 120;
const TOAST_PAD_Y: i32 = 24;
const TOAST_PAD_X: i32 = 32;

/// Lays out `overlay` on `frame`, over whatever is drawn already.
pub fn build<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, overlay: Overlay, light: Light) {
    match overlay {
        Overlay::Frontlight => pull_down(frame, light),
        Overlay::LowBattery(percent) => low_battery(frame, percent),
        Overlay::Charging(percent) => {
            let mut line = Buf::<32>::new();
            // Fits: "Charging, 100%".
            line.write_cut(format_args!("{}, {percent}%", s::CHARGING));
            toast(frame, Icon::Bolt, line.as_str());
        }
        Overlay::CardOut => toast(frame, Icon::Sd, s::CARD_OUT),
    }
}

fn low_battery<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, percent: u8) {
    let mut title = Buf::<24>::new();
    // Fits: "Battery at 100%".
    title.write_cut(format_args!("{} {percent}%", s::BATTERY_AT));
    dialog(frame, Some(Icon::BatteryLow), title.as_str(), s::LOW_BATTERY_BODY, &[(s::OK, Action::CloseOverlay, true)]);
}

/// A modal dialog (`.dialog`): an optional icon and a title, the body, and
/// buttons side by side, each (label, action, primary). Its taps win over
/// the screen under it, and a tap outside does nothing.
pub fn dialog<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, icon: Option<Icon>, title: &str, body: &str, buttons: &[(&str, Action, bool)]) {
    let (h2, p) = (&text::BOLD_38, &text::REGULAR_30);
    let width = SCREEN_SIZE.width as i32 - 2 * SIDE;
    let inner = width - 2 * DIALOG_PAD;
    let left = SIDE + DIALOG_PAD;
    let title_left = left + icon.map_or(0, |_| IconSize::M as i32 + 16);
    let title_w = inner - (title_left - left);
    let title_lines = h2.wrap(title, title_w, 3).count() as i32;
    let body_lines = p.wrap(body, inner, 8).count() as i32;
    let height = 2 * DIALOG_PAD + title_lines * h2.line_height() + GAP + body_lines * p.line_height() + GAP + BUTTON;
    let dialog = Rectangle::new(Point::new(SIDE, DIALOG_TOP), Size::new(width as u32, height as u32));
    frame.tappable_over(Rectangle::new(Point::zero(), SCREEN_SIZE), Action::Nothing);

    frame.paint(|t| gfx::outline_rounded(t, dialog, RADIUS, LINE, INK, PAPER));
    let mut y = DIALOG_TOP + DIALOG_PAD;
    if let Some(icon) = icon {
        frame.icon(icon, IconSize::M, Point::new(left, y + (h2.line_height() - IconSize::M as i32) / 2), INK);
    }
    for line in h2.wrap(title, title_w, 3) {
        frame.text(h2, line, Point::new(title_left, y), title_w as u32, Align::Left, INK);
        y += h2.line_height();
    }
    y += GAP;
    for line in p.wrap(body, inner, 8) {
        frame.text(p, line, Point::new(left, y), inner as u32, Align::Left, INK);
        y += p.line_height();
    }
    let n = buttons.len().max(1) as i32;
    let button_w = (inner - (n - 1) * GAP) / n;
    let top = DIALOG_TOP + height - DIALOG_PAD - BUTTON;
    let bold = &text::BOLD_30;
    for (i, &(label, action, primary)) in buttons.iter().enumerate() {
        // Fits: a dialog has one to three buttons.
        let area = Rectangle::new(Point::new(left + i as i32 * (button_w + GAP), top), Size::new(button_w as u32, BUTTON as u32));
        let ink = if primary { PAPER } else { INK };
        if primary {
            frame.paint(|t| gfx::fill_rounded(t, area, RADIUS, INK));
        }
        frame.text(bold, label, Point::new(area.top_left.x, top + (BUTTON - bold.line_height()) / 2), button_w as u32, Align::Center, ink);
        frame.tappable_over(area, action);
    }
}

/// A black bar near the bottom with an icon and one line of white text.
fn toast<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, icon: Icon, line: &str) {
    let font = &text::REGULAR_30;
    let height = 2 * TOAST_PAD_Y + font.line_height().max(IconSize::M as i32);
    let area = Rectangle::new(
        Point::new(SIDE, SCREEN_SIZE.height as i32 - TOAST_BOTTOM - height),
        Size::new(SCREEN_SIZE.width - 2 * SIDE as u32, height as u32),
    );
    frame.paint(|t| gfx::fill_rounded(t, area, RADIUS, INK));
    let left = area.top_left.x + TOAST_PAD_X;
    let mid = area.top_left.y + height / 2;
    frame.icon(icon, IconSize::M, Point::new(left, mid - IconSize::M as i32 / 2), PAPER);
    let text_left = left + IconSize::M as i32 + GAP;
    let width = (area.top_left.x + area.size.width as i32 - TOAST_PAD_X - text_left) as u32;
    frame.text(font, line, Point::new(text_left, mid - font.line_height() / 2), width, Align::Left, PAPER);
}

/// Sizes from `design/kinda.css` (`.pull`, `.ph`, `.lrow`, `.slider`).
const PULL_TOP: i32 = 24;
const PULL_LEFT: i32 = 32;
const PULL_RIGHT: i32 = 24;
const PULL_BOTTOM: i32 = 20;
const PULL_GAP: i32 = 4;
const PULL_ROW: i32 = 80;
const LABEL_PAD: i32 = 16;
const SLIDER_BUTTON: i32 = 64;
const TRACK: i32 = 28;
const HANDLE: Size = Size::new(72, 4);
/// Tap targets along a track: 0, 5, ... 100%.
const TRACK_STOPS: i32 = 21;

/// The pull-down's height, so taps below it close it.
pub fn pull_down_height() -> i32 {
    let label = LABEL_PAD + text::REGULAR_26.line_height();
    PULL_TOP + PULL_ROW + 2 * (PULL_GAP + label + PULL_GAP + PULL_ROW) + PULL_GAP + LABEL_PAD + HANDLE.height as i32 + PULL_BOTTOM + LINE as i32
}

/// The frontlight pull-down: the toggle, then brightness and warmth as a
/// dotted range line with a black bar, - and + on its sides.
fn pull_down<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, light: Light) {
    let width = SCREEN_SIZE.width as i32;
    let height = pull_down_height();
    let area = Rectangle::new(Point::zero(), Size::new(width as u32, height as u32));
    let right = width - PULL_RIGHT;
    let mut y = PULL_TOP;

    // Header: sun, "Frontlight", the toggle. The whole row toggles.
    let header = Rectangle::new(Point::new(0, y), Size::new(width as u32, PULL_ROW as u32));
    frame.tappable(header, Action::LightToggle);
    // The panel with a 2 px bottom edge and round bottom corners, like
    // CSS's border-bottom: an ink shape, and the paper one 2 px higher on
    // it. Both start above the screen so their top corners don't show.
    frame.paint(|t| {
        let shape = Rectangle::new(Point::new(0, -(RADIUS as i32)), Size::new(width as u32, (height + RADIUS as i32) as u32));
        gfx::fill_rounded(t, shape, RADIUS, INK)?;
        gfx::fill_rounded(t, shape.translate(Point::new(0, -(LINE as i32))), RADIUS, PAPER)
    });
    frame.icon(Icon::Sun, IconSize::M, Point::new(PULL_LEFT, y + (PULL_ROW - IconSize::M as i32) / 2), INK);
    let bold = &text::BOLD_30;
    let title_left = PULL_LEFT + IconSize::M as i32 + 20;
    frame.text(bold, s::FRONTLIGHT, Point::new(title_left, y + (PULL_ROW - bold.line_height()) / 2), 300, Align::Left, INK);
    frame.toggle(light.on, right - 8, y + PULL_ROW / 2);
    y += PULL_ROW + PULL_GAP;

    for (warmth, label, value) in [(false, s::BRIGHTNESS, light.brightness), (true, s::WARMTH, light.warmth)] {
        let small = &text::REGULAR_26;
        y += LABEL_PAD;
        let mut percent = Buf::<8>::new();
        // Fits: at most "100%".
        percent.write_cut(format_args!("{value}%"));
        let label_width = (right - 8 - PULL_LEFT) as u32;
        frame.text(small, label, Point::new(PULL_LEFT, y), label_width, Align::Left, INK);
        frame.text(small, percent.as_str(), Point::new(PULL_LEFT, y), label_width, Align::Right, INK);
        y += small.line_height() + PULL_GAP;
        slider(frame, warmth, value, y);
        y += PULL_ROW + PULL_GAP;
    }

    let handle = Rectangle::new(Point::new((width - HANDLE.width as i32) / 2, y + LABEL_PAD), HANDLE);
    frame.paint(|t| gfx::fill_rounded(t, handle, 2, INK));
    // Below the pull-down, a tap closes it and does nothing else.
    frame.tappable(Rectangle::new(Point::new(0, height), SCREEN_SIZE - Size::new(0, height as u32)), Action::CloseOverlay);
    frame.tappable(area, Action::Nothing);
}

/// One slider row at `top`: -, the track, +.
fn slider<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, warmth: bool, value: u8, top: i32) {
    // `.pull .slider` starts 16 px left of the content and ends at its right.
    let left = PULL_LEFT - 16;
    let right = SCREEN_SIZE.width as i32 - PULL_RIGHT;
    let minus = Rectangle::new(Point::new(left, top), Size::new(SLIDER_BUTTON as u32, PULL_ROW as u32));
    let plus = Rectangle::new(Point::new(right - SLIDER_BUTTON, top), Size::new(SLIDER_BUTTON as u32, PULL_ROW as u32));
    let step = STEP as i8;
    frame.tappable(minus, Action::LightStep { warmth, delta: -step });
    frame.tappable(plus, Action::LightStep { warmth, delta: step });
    let icon_y = top + (PULL_ROW - IconSize::S as i32) / 2;
    let icon_x = (SLIDER_BUTTON - IconSize::S as i32) / 2;
    frame.icon(Icon::Minus, IconSize::S, Point::new(minus.top_left.x + icon_x, icon_y), INK);
    frame.icon(Icon::Plus, IconSize::S, Point::new(plus.top_left.x + icon_x, icon_y), INK);

    let track_left = minus.top_left.x + SLIDER_BUTTON + 8;
    let track_width = plus.top_left.x - 8 - track_left;
    let mid = top + PULL_ROW / 2;
    // Tap stops over the whole row height, so the 28 px track is easy to hit.
    for i in 0..TRACK_STOPS {
        let x0 = track_left + track_width * i / TRACK_STOPS;
        let x1 = track_left + track_width * (i + 1) / TRACK_STOPS;
        let stop = Rectangle::new(Point::new(x0, top), Size::new((x1 - x0) as u32, PULL_ROW as u32));
        frame.tappable(stop, Action::LightSet { warmth, value: (i * 100 / (TRACK_STOPS - 1)) as u8 });
    }
    let bar = Rectangle::new(Point::new(track_left, mid - TRACK / 2), Size::new((track_width * i32::from(value) / 100) as u32, TRACK as u32));
    frame.paint(|t| {
        // Dotted range line: 2 px on, 4 off, 2 px thick.
        let mut x = track_left + bar.size.width as i32;
        while x < track_left + track_width {
            t.fill_solid(&Rectangle::new(Point::new(x, mid - 1), Size::new(2, 2)), INK)?;
            x += 6;
        }
        gfx::fill_rounded(t, bar, 4, INK)
    });
}
