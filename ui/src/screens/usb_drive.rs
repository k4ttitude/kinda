//! The USB drive (`20-usb-*.html`): one empty state per step, with a Stop
//! button while the card is or may be with a PC.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{library::button, strip};
use crate::{
    gfx::Icon,
    nav::{Action, Drive},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT},
};

/// The Stop button, and the space above and below it (`actions(page=True)`).
const BUTTON: u32 = 60;
const BUTTON_PAD: u32 = 32;

/// Every text the screen shows, for the test that they fit.
#[cfg(test)]
pub(super) const BODIES: [&str; 6] =
    [s::USB_WAITING_BODY, s::USB_CONNECTED_BODY, s::USB_EJECTED_BODY, s::USB_CLOSING_BODY, s::USB_NO_CARD_BODY, s::USB_FAILED_BODY];

pub fn screen<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, drive: Drive) {
    let (icon, title, body) = match drive {
        Drive::Waiting => (Icon::Transfer, s::USB_WAITING, s::USB_WAITING_BODY),
        Drive::Connected => (Icon::Transfer, s::USB_CONNECTED, s::USB_CONNECTED_BODY),
        Drive::Ejected => (Icon::Check, s::USB_EJECTED, s::USB_EJECTED_BODY),
        Drive::Closing => (Icon::Sd, s::USB_CLOSING, s::USB_CLOSING_BODY),
        Drive::NoCard => (Icon::Sd, s::NO_CARD_TITLE, s::USB_NO_CARD_BODY),
        Drive::Failed => (Icon::Alert, s::USB_FAILED, s::USB_FAILED_BODY),
    };
    strip(frame, false);
    match drive {
        Drive::Waiting | Drive::Connected => {
            frame.header(s::USB_DRIVE, false);
            let area = frame.take_bottom(BUTTON + 2 * BUTTON_PAD);
            // Fits: 32.
            let at = Point::new(LEFT, area.top_left.y + BUTTON_PAD as i32);
            button(frame, Rectangle::new(at, Size::new(CONTENT_WIDTH, BUTTON)), s::USB_STOP, None, true, Action::Back);
        }
        // Kinda restarts by itself: nothing to tap.
        Drive::Ejected | Drive::Closing => frame.header(s::USB_DRIVE, false),
        Drive::NoCard | Drive::Failed => frame.header(s::USB_DRIVE, true),
    }
    frame.empty(icon, title, body);
}
