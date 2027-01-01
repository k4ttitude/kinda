//! Wi-Fi (`15-wifi*.html`): the networks, one network, joining, and what
//! came of it. The mockups have a switch for the radio; here it's on only
//! while a job runs, so there's none.

use alloc::string::String;

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Ctx, foot_note, get_fonts, keyboard, library::button, strip, sync, transfer};
use crate::{
    gfx::{
        self, INK, Icon, IconSize,
        text::{self, Align, Buf},
    },
    nav::{
        Action, Screen,
        net::{ClockError, Do, Failed, Net, Page, Task, WIFI_ROWS},
        sync::error_text,
    },
    net::{Failure, Lock, Network, net_fonts::OFFERS},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT},
};

const BUTTON: u32 = 60;
/// Above and below the buttons at the foot, and between them.
const PAD: u32 = 32;
const BETWEEN: u32 = 16;
/// Left and right of an empty screen's button label (`.btn`).
const LABEL_PAD: u32 = 32;
/// How far a tap may miss that button, which is small, on every side: the
/// 80 px target of design rule 12 and a bit.
const NEAR: u32 = 16;
const ROW: u32 = 96;

pub fn screen<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, ctx: &Ctx<'_>, page: Page) {
    strip(frame);
    let net = ctx.net;
    match page {
        Page::Wifi { page } => networks(frame, net, page),
        Page::Saved(i) => saved(frame, net, i),
        Page::Password => password(frame, net),
        Page::Busy(task) => busy(frame, net, task),
        Page::Online => online(frame, net),
        Page::Failed => failed(frame, net),
        Page::Sync => sync::home(frame, ctx),
        Page::Type(field) => sync::type_field(frame, net, field),
        Page::Choose => sync::choose(frame, net),
        Page::Agreed => sync::agreed(frame, net),
        Page::Transfer => transfer::screen(frame, net),
        Page::Fonts { get, page } => get_fonts::screen(frame, ctx, get, page),
    }
}

/// The saved networks, then those found, `WIFI_ROWS` a page.
fn networks<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net, page: u8) {
    frame.header(s::WIFI, true);
    let pages = net.wifi_pages();
    if pages > 1 {
        frame.pager(page.into(), pages.into());
    }
    let look = (if net.found().is_some() { s::WIFI_LOOK_AGAIN } else { s::WIFI_LOOK }, Action::Net(Do::Look));
    let saved = net.networks();
    let nearby = net.nearby();
    if saved.is_empty() && nearby.is_empty() {
        let (title, body) = if net.found().is_some() { (s::WIFI_NONE, s::WIFI_NONE_BODY) } else { (s::WIFI_START, s::WIFI_START_BODY) };
        return empty(frame, Icon::Wifi, title, body, look, true);
    }
    // Text only: the networks are what this screen is for.
    buttons(frame, &[(look.0, None, false, look.1)]);
    let first = usize::from(page) * WIFI_ROWS;
    let shown = first..first + WIFI_ROWS;
    let (mut in_saved, mut in_nearby) = (false, false);
    for (i, row) in (0..saved.len() + nearby.len()).enumerate().filter(|(i, _)| shown.contains(i)) {
        let divider = i + 1 < shown.end && i + 1 != saved.len() && i + 1 < saved.len() + nearby.len();
        if let Some(access) = saved.get(row) {
            if !core::mem::replace(&mut in_saved, true) {
                frame.group(s::WIFI_SAVED, None);
            }
            // Fits: at most `MAX_SAVED`.
            network(frame, &access.ssid.name(), None, access.password.is_some(), divider, Do::OpenSaved(i as u8));
        } else if let Some(&(at, found)) = nearby.get(row - saved.len()) {
            if !core::mem::replace(&mut in_nearby, true) {
                frame.group(s::WIFI_NEARBY, None);
            }
            network(frame, &found.ssid.name(), Some(found), found.lock != Lock::Open, divider, Do::Pick(at));
        }
    }
}

/// A network's row: its name, then a lock and its signal (`net`).
fn network<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, name: &str, found: Option<&Network>, locked: bool, divider: bool, does: Do) {
    let area = frame.take(ROW);
    let (y, h) = (area.top_left.y, ROW as i32);
    let mut right = LEFT + CONTENT_WIDTH as i32;
    if let Some(found) = found {
        let icon = match found.bars() {
            3.. => Icon::Signal3,
            2 => Icon::Signal2,
            0..=1 => Icon::Signal1,
        };
        right -= IconSize::M as i32;
        frame.icon(icon, IconSize::M, Point::new(right, y + (h - IconSize::M as i32) / 2), INK);
        right -= 16;
    }
    if locked {
        right -= IconSize::S as i32;
        frame.icon(Icon::Lock, IconSize::S, Point::new(right, y + (h - IconSize::S as i32) / 2), INK);
        right -= 16;
    }
    let font = &text::REGULAR_30;
    // Positive: two icons and their gaps are far narrower than the row.
    frame.text(font, name, Point::new(LEFT, y + (h - font.line_height()) / 2), (right - LEFT) as u32, Align::Left, INK);
    if divider {
        frame.paint(|t| gfx::dotted_line(t, LEFT, y + h - 1, CONTENT_WIDTH, INK));
    }
    frame.tappable(area, Action::Net(does));
}

fn saved<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net, i: u8) {
    let Some(access) = net.networks().get(usize::from(i)) else {
        frame.header(s::WIFI, true);
        return;
    };
    frame.header(&access.ssid.name(), true);
    frame.facts(&[(s::WIFI_SECURITY, if access.password.is_some() { s::WIFI_WITH_PASSWORD } else { s::WIFI_OPEN }), (s::WIFI_PASSWORD, stored(access.password.is_some(), net.is_saved(&access.ssid)))]);
    // Neither is filled: Kinda connects by itself, as the note says.
    buttons(frame, &[(s::WIFI_CONNECT, None, false, Action::Net(Do::Connect(i))), (s::WIFI_FORGET, Some(Icon::Trash), false, Action::Net(Do::Forget(i)))]);
    foot_note(frame, s::WIFI_CONNECT_NOTE);
}

/// Where a saved password is.
fn stored(has_password: bool, on_card: bool) -> &'static str {
    match (has_password, on_card) {
        (false, _) => s::WIFI_PASSWORD_NONE,
        (true, true) => s::WIFI_PASSWORD_SEALED,
        (true, false) => s::WIFI_PASSWORD_IN_MEMORY,
    }
}

/// `Connect to "Nhà Lan"`.
fn join_title(net: &Net) -> String {
    alloc::format!("{} \u{201C}{}\u{201D}", s::WIFI_CONNECT_TO, net.joining_name())
}

fn password<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    frame.header(&join_title(net), true);
    let typed = if net.typed_shown() { keyboard::Typed::Shown } else { keyboard::Typed::Hidden };
    let message = net.message().unwrap_or(if net.can_seal() { s::PASSWORD_KEPT } else { s::PASSWORD_NOT_KEPT });
    keyboard::field(frame, s::WIFI_PASSWORD, net.typed(), Some(typed), message);
    keyboard::keyboard(frame, net.layer(), s::WIFI_CONNECT);
}

fn busy<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net, task: Task) {
    let title = match task {
        Task::Look | Task::Join => s::WIFI,
        Task::Time => s::DATE_AND_TIME,
        Task::SignIn | Task::Register | Task::Sync => s::SYNC,
        Task::Serve => s::FILE_TRANSFER,
        Task::Font(_) => s::FONTS,
    };
    frame.header(title, false);
    let name;
    let (icon, title, body) = match task {
        Task::Look => (Icon::Wifi, s::WIFI_LOOKING, s::WIFI_LOOKING_BODY),
        Task::Join => {
            name = alloc::format!("{} {}", s::WIFI_JOINING, net.joining_name());
            (Icon::Wifi, name.as_str(), s::WIFI_JOINING_BODY)
        }
        Task::Time => (Icon::Wifi, s::CLOCK_UPDATING, s::WIFI_JOINING_BODY),
        Task::SignIn => (Icon::Wifi, s::SYNC_SIGNING_IN, s::SYNC_RUNNING_BODY),
        Task::Register => (Icon::Wifi, s::SYNC_REGISTERING, s::SYNC_RUNNING_BODY),
        Task::Sync => (Icon::Wifi, s::SYNC_RUNNING, s::SYNC_RUNNING_BODY),
        Task::Serve => (Icon::Wifi, s::TRANSFER_STARTING, s::TRANSFER_STARTING_BODY),
        Task::Font(at) => {
            name = alloc::format!("{} {}", s::FONT_GETTING, OFFERS.get(usize::from(at)).map_or("", |offer| offer.name));
            (Icon::Font, name.as_str(), s::FONT_GETTING_BODY)
        }
    };
    // Text only, as Cancel is in a dialog.
    empty(frame, icon, title, body, (s::CANCEL, Action::Net(Do::Cancel)), false);
}

fn online<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    frame.header(&net.joining_name(), true);
    let mut address = Buf::<20>::new();
    if let Some(online) = net.online() {
        let [a, b, c, d] = online.address;
        // Fits: at most 15 characters.
        address.write_cut(format_args!("{a}.{b}.{c}.{d}"));
    }
    frame.facts(&[(s::WIFI_STATUS, s::WIFI_WORKS), (s::WIFI_ADDRESS, address.as_str())]);
    // No button: back is all there is to do. The note keeps off the edge.
    frame.take_bottom(PAD / 2);
    foot_note(frame, s::WIFI_ONLINE_NOTE);
}

fn failed<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, net: &Net) {
    let Some(failed) = net.failed() else { return frame.header(s::WIFI, true) };
    let (title, icon, next) = match failed {
        Failed::Job(Failure::Sync(_)) => (s::SYNC, Icon::Alert, Some((s::TRY_AGAIN, Action::Net(Do::Again)))),
        Failed::Job(Failure::Idle | Failure::Guessed) => (s::FILE_TRANSFER, Icon::Transfer, Some((s::TRANSFER_AGAIN, Action::Net(Do::Again)))),
        // Another try has the same password: where to type the new one.
        Failed::Job(Failure::Password) => (s::WIFI, Icon::WifiOff, Some((s::FONTS_WIFI, Action::Open(Screen::Net(Page::Wifi { page: 0 }))))),
        Failed::Job(_) => (s::WIFI, Icon::WifiOff, Some((s::TRY_AGAIN, Action::Net(Do::Again)))),
        Failed::NoNetwork => (s::WIFI, Icon::WifiOff, Some((s::FONTS_WIFI, Action::Open(Screen::Net(Page::Wifi { page: 0 }))))),
        Failed::Clock(ClockError::NoAnswer | ClockError::Chip) => (s::DATE_AND_TIME, Icon::Alert, Some((s::TRY_AGAIN, Action::Net(Do::Again)))),
        // Back leads to where it's set by hand.
        Failed::Clock(ClockError::NotSet | ClockError::Odd) => (s::DATE_AND_TIME, Icon::Alert, None),
        // Another try can't change what kind of network or book it is.
        Failed::Unsupported => (s::WIFI, Icon::WifiOff, None),
        Failed::NoBook | Failed::NotEpub | Failed::Markup | Failed::Book => (s::SYNC, Icon::Book, None),
    };
    frame.header(title, true);
    let (title, body) = failure_text(failed);
    match next {
        Some(next) => empty(frame, icon, title, body, next, true),
        None => frame.empty(icon, title, body),
    }
}

/// A failure's title and what to do about it.
fn failure_text(failed: Failed) -> (&'static str, &'static str) {
    match failed {
        Failed::Unsupported => (s::WIFI_UNSUPPORTED, s::WIFI_UNSUPPORTED_BODY),
        Failed::Job(why) => match why {
            Failure::Radio => (s::WIFI_RADIO, s::WIFI_RADIO_BODY),
            Failure::OutOfReach => (s::WIFI_OUT_OF_REACH, s::WIFI_OUT_OF_REACH_BODY),
            Failure::Password => (s::WIFI_REFUSED, s::WIFI_PASSWORD_CHANGED),
            Failure::Refused => (s::WIFI_REFUSED, s::WIFI_REFUSED_BODY),
            Failure::NoAddress => (s::WIFI_NO_ADDRESS, s::WIFI_NO_ADDRESS_BODY),
            Failure::TimedOut => (s::WIFI_TIMED_OUT, s::WIFI_TIMED_OUT_BODY),
            Failure::Sync(e) => error_text(e),
            // The list of fonts shows those.
            Failure::Font(_) => (s::FONT_NOT_GOT, s::FONT_CHANGED),
            Failure::Idle => (s::TRANSFER_IDLE, s::TRANSFER_IDLE_BODY),
            Failure::Guessed => (s::TRANSFER_GUESSED, s::TRANSFER_GUESSED_BODY),
        },
        Failed::Clock(ClockError::NotSet) => (s::CLOCK_SET_FIRST, s::CLOCK_SET_FIRST_BODY),
        Failed::Clock(ClockError::Odd) => (s::CLOCK_CANT_UPDATE, s::CLOCK_ODD),
        Failed::Clock(ClockError::NoAnswer) => (s::CLOCK_NO_ANSWER, s::CLOCK_NO_ANSWER_BODY),
        Failed::Clock(ClockError::Chip) => (s::CLOCK_CANT_UPDATE, s::CLOCK_FAILED),
        Failed::NoNetwork => (s::SYNC_NO_NETWORK, s::SYNC_NO_NETWORK_BODY),
        Failed::NoBook => (s::SYNC_NEEDS_BOOK, s::SYNC_NEEDS_BOOK_BODY),
        Failed::NotEpub => (s::SYNC_NEEDS_EPUB, s::SYNC_NEEDS_EPUB_BODY),
        Failed::Markup => (s::SYNC_MARKUP, s::SYNC_MARKUP_BODY),
        Failed::Book => (s::SYNC_BOOK_ERROR, s::SYNC_BOOK_ERROR_BODY),
    }
}

/// An empty state with one button under its text (`empty(.., btn)`), as wide
/// as its label needs. Filled if `primary`.
pub(super) fn empty<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, icon: Icon, title: &str, body: &str, (label, action): (&str, Action), primary: bool) {
    let area = frame.rest();
    let y = frame.empty_in(area, icon, title, body, PAD + BUTTON) + PAD as i32;
    // Fits: a label is a few words. `min` also keeps the subtraction below
    // from going under zero.
    let width = (text::BOLD_30.width(label).max(0) as u32 + 2 * LABEL_PAD).min(CONTENT_WIDTH);
    let area = Rectangle::new(Point::new(LEFT + (CONTENT_WIDTH - width) as i32 / 2, y), Size::new(width, BUTTON));
    button(frame, area, label, None, primary, action);
    frame.tappable(Rectangle::new(area.top_left - Point::new_equal(NEAR as i32), area.size + Size::new_equal(2 * NEAR)), action);
}

/// Buttons at the foot, one under the other (`actions(col, page)`).
pub(super) fn buttons<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, buttons: &[(&str, Option<Icon>, bool, Action)]) {
    // Fits: two or three buttons.
    let count = buttons.len() as u32;
    let area = frame.take_bottom(2 * PAD + count * BUTTON + count.saturating_sub(1) * BETWEEN);
    let mut y = area.top_left.y + PAD as i32;
    for &(label, icon, primary, action) in buttons {
        button(frame, Rectangle::new(Point::new(LEFT, y), Size::new(CONTENT_WIDTH, BUTTON)), label, icon, primary, action);
        y += (BUTTON + BETWEEN) as i32;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::net::SyncError;
    use crate::{
        SCREEN_SIZE,
        view::{EMPTY_LINES, EMPTY_WIDTH, SAFE},
    };

    fn sync_errors() -> impl Iterator<Item = SyncError> {
        use crate::net::ConnectError::*;
        [Name, Refused, Certificate, Date, Secure, NoClock].into_iter().map(SyncError::Connect).chain([SyncError::SignIn, SyncError::Taken, SyncError::Closed, SyncError::Status(404), SyncError::Status(301), SyncError::Status(502), SyncError::Garbled])
    }

    #[test]
    fn the_longest_text_and_its_button_fit_under_tabs() {
        let button = |y| {
            let mut frame = Frame::hit_test(Point::new(SCREEN_SIZE.width as i32 / 2, y));
            frame.header(s::FONTS, true);
            // The tabs of the fonts screen.
            frame.take(80);
            let (title, body) = ("network ".repeat(40), "network ".repeat(200));
            empty(&mut frame, Icon::Wifi, &title, &body, (s::CANCEL, Action::Net(Do::Cancel)), false);
            frame.hit() == Some(Action::Net(Do::Cancel))
        };
        let last = (0..SCREEN_SIZE.height as i32).rev().find(|&y| button(y)).expect("no button");
        assert!(last < SAFE.top_left.y + SAFE.size.height as i32 - PAD as i32, "{last}");
    }

    #[test]
    fn every_failure_fits_its_screen() {
        let all: Vec<Failed> = [Failure::Radio, Failure::OutOfReach, Failure::Password, Failure::Refused, Failure::NoAddress, Failure::TimedOut, Failure::Idle, Failure::Guessed].into_iter().map(Failed::Job).chain([Failed::Unsupported, Failed::Clock(ClockError::NotSet), Failed::Clock(ClockError::Odd), Failed::Clock(ClockError::NoAnswer), Failed::Clock(ClockError::Chip), Failed::NoNetwork, Failed::NoBook, Failed::NotEpub, Failed::Markup, Failed::Book]).chain(sync_errors().map(|e| Failed::Job(Failure::Sync(e)))).collect();
        for failed in all {
            let (title, body) = failure_text(failed);
            assert!(text::REGULAR_30.wrap(body, EMPTY_WIDTH as i32, usize::MAX).count() <= EMPTY_LINES, "{failed:?}");
            assert!(text::BOLD_38.wrap(title, EMPTY_WIDTH as i32, usize::MAX).count() <= 2, "{failed:?}");
        }
        for body in [s::WIFI_START_BODY, s::WIFI_NONE_BODY, s::WIFI_LOOKING_BODY, s::WIFI_JOINING_BODY, s::SYNC_RUNNING_BODY, s::TRANSFER_STARTING_BODY, s::FONTS_OFFLINE_BODY, s::FONT_GETTING_BODY] {
            assert!(text::REGULAR_30.wrap(body, EMPTY_WIDTH as i32, usize::MAX).count() <= EMPTY_LINES, "{body}");
        }
        for note in [s::WIFI_ONLINE_NOTE, s::WIFI_CONNECT_NOTE, s::SYNC_ABOUT, s::SYNC_NOTE, s::SYNC_PLAIN, s::SYNC_FILL_IN, s::SYNC_ABOUT_THERE] {
            assert!(text::REGULAR_26.wrap(note, CONTENT_WIDTH as i32, usize::MAX).count() <= 4, "{note}");
        }
        for message in [s::PASSWORD_KEPT, s::PASSWORD_NOT_KEPT, s::WRONG_PASSWORD, s::PASSWORD_LENGTH, s::SYNC_SERVER_NOTE, s::SYNC_USER_NOTE, s::SYNC_PASSWORD_NOTE, s::ADDRESS_BAD, s::ADDRESS_SCHEME, s::ADDRESS_PORT] {
            assert!(text::REGULAR_22.wrap(message, CONTENT_WIDTH as i32, usize::MAX).count() <= 3, "{message}");
        }
    }
}
