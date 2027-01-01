//! Fonts (`14-fonts*.html`): what the card has, and what Kinda can get. The
//! samples are pictures (`tools/font_list.py`), so nothing has to be loaded
//! or downloaded to show them.

use alloc::{format, string::String};

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{Ctx, library::button, wifi};
use crate::{
    fonts::{Family, Source},
    gfx::{
        self, INK, Icon, IconSize,
        text::{self, Align},
    },
    nav::{
        Action, Screen,
        get_fonts::{GET_ROWS, is_installed, lacks_vietnamese},
        net::{Do, Net, Page},
    },
    net::{ConnectError, Failure, FontError, net_fonts::OFFERS},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT},
};

const TABS: u32 = 80;
const TAB_BAR: u32 = 4;
/// `x3` rows: the name, what it has, and a sample.
const ROW: u32 = 150;
/// The "Get" button, or "Installed".
const SIDE: u32 = 150;
const BUTTON: u32 = 60;

/// A sample's size (`SAMPLE_SIZE` in `tools/font_list.py`).
const SAMPLE: Size = Size::new(400, 40);

/// A line in each font, as ink: two pixels a byte, 15 is black.
static SAMPLES: [(&str, &[u8]); 13] = [
    ("Atkinson Hyperlegible", include_bytes!("../../fonts/samples/AtkinsonHyperlegible.bin")),
    ("Crimson Pro", include_bytes!("../../fonts/samples/CrimsonPro.bin")),
    ("EB Garamond", include_bytes!("../../fonts/samples/EBGaramond.bin")),
    ("IBM Plex Serif", include_bytes!("../../fonts/samples/IBMPlexSerif.bin")),
    ("Literata", include_bytes!("../../fonts/samples/Literata.bin")),
    ("Lora", include_bytes!("../../fonts/samples/Lora.bin")),
    ("Merriweather", include_bytes!("../../fonts/samples/Merriweather.bin")),
    ("Noto Sans", include_bytes!("../../fonts/samples/NotoSans.bin")),
    ("Noto Serif", include_bytes!("../../fonts/samples/NotoSerif.bin")),
    ("Source Sans 3", include_bytes!("../../fonts/samples/SourceSans3.bin")),
    ("Source Serif 4", include_bytes!("../../fonts/samples/SourceSerif4.bin")),
    ("Spectral", include_bytes!("../../fonts/samples/Spectral.bin")),
    ("Vollkorn", include_bytes!("../../fonts/samples/Vollkorn.bin")),
];

pub fn screen<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, ctx: &Ctx<'_>, get: bool, page: u8) {
    frame.header(s::FONTS, true);
    tabs(frame, get);
    if get && ctx.net.networks().is_empty() {
        let settings = (s::FONTS_WIFI, Action::Open(Screen::Net(Page::Wifi { page: 0 })));
        return wifi::empty(frame, Icon::WifiOff, s::FONTS_OFFLINE, s::FONTS_OFFLINE_BODY, settings, true);
    }
    let count = if get { OFFERS.len() } else { ctx.families.len() };
    let pages = count.div_ceil(GET_ROWS).max(1);
    if pages > 1 {
        // Saturates: a card has far fewer fonts.
        frame.pager(page.into(), u16::try_from(pages).unwrap_or(u16::MAX));
    }
    let shown = (0..count).skip(usize::from(page) * GET_ROWS).take(GET_ROWS);
    let last = shown.clone().next_back();
    for at in shown {
        let area = frame.take(ROW);
        if get { offer(frame, area, ctx.net, ctx.families, at) } else { installed(frame, area, ctx.families, at) }
        if Some(at) != last {
            // Fits: on the screen.
            let y = area.top_left.y + ROW as i32 - 1;
            frame.paint(|t| gfx::dotted_line(t, LEFT, y, CONTENT_WIDTH, INK));
        }
    }
}

/// The tabs, at the top as the list under them has a pager (`tabs`).
fn tabs<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, get: bool) {
    let area = frame.take(TABS);
    let half = CONTENT_WIDTH / 2;
    for (i, (label, tab)) in [(s::FONTS_INSTALLED, false), (s::FONTS_GET, true)].into_iter().enumerate() {
        // Fits: 0 or half the width.
        let at = Point::new(LEFT + i as i32 * half as i32, area.top_left.y);
        let font = if tab == get { &text::BOLD_30 } else { &text::REGULAR_30 };
        frame.text(font, label, at + Point::new(0, (TABS as i32 - font.line_height()) / 2), half, Align::Center, INK);
        let height = if tab == get { TAB_BAR } else { 1 };
        frame.paint(|t| t.fill_solid(&Rectangle::new(at + Point::new(0, (TABS - height) as i32), Size::new(half, height)), INK));
        frame.tappable(Rectangle::new(at, Size::new(half, TABS)), Action::Net(Do::FontTab(tab)));
    }
}

fn installed<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, families: &[Family], at: usize) {
    let Some(family) = families.get(at) else { return };
    let builtin = matches!(family.faces[0], Some(Source::Builtin(_)));
    let mut what = if builtin { format!("{} · {} {}", s::BUILT_IN, family.styles(), s::STYLES) } else { format!("{} {}", family.styles(), s::STYLES) };
    if lacks_vietnamese(&family.name) {
        what += s::FONT_NO_VIETNAMESE;
    }
    lines(frame, area, CONTENT_WIDTH, &family.name, &what);
    sample(frame, area, &family.name);
}

fn offer<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, net: &Net, families: &[Family], at: usize) {
    let Some(offer) = OFFERS.get(at) else { return };
    // Fits: the list is a few entries long.
    let failed = net.font_failed().filter(|&(failed, _)| usize::from(failed) == at).map(|(_, why)| why);
    let what = match failed {
        Some(_) => String::from(s::FONT_NOT_GOT),
        None => {
            let vietnamese = if offer.vietnamese { "" } else { s::FONT_NO_VIETNAMESE };
            format!("{} {} · {}{vietnamese}", offer.files.len(), s::STYLES, megabytes(offer.size()))
        }
    };
    lines(frame, area, CONTENT_WIDTH - SIDE - 16, offer.name, &what);
    match failed {
        // Over the whole width: the button is above it.
        Some(why) => frame.text(&text::REGULAR_26, reason(why), Point::new(LEFT, area.top_left.y + 100), CONTENT_WIDTH, Align::Left, INK),
        None => sample(frame, area, offer.name),
    }
    // Fits: on the screen.
    let right = LEFT + (CONTENT_WIDTH - SIDE) as i32;
    let button_area = Rectangle::new(Point::new(right, area.top_left.y + 20), Size::new(SIDE, BUTTON));
    if is_installed(offer, families) {
        let font = &text::REGULAR_26;
        let y = button_area.top_left.y + (BUTTON as i32 - font.line_height()) / 2;
        frame.icon(Icon::Check, IconSize::S, Point::new(right, button_area.top_left.y + (BUTTON as i32 - IconSize::S as i32) / 2), INK);
        frame.text(font, s::FONTS_INSTALLED, Point::new(right, y), SIDE, Align::Right, INK);
    } else {
        // Fits: see above.
        let action = Action::Net(Do::GetFont(at as u8));
        let (label, icon) = if failed.is_some() { (s::FONT_RETRY, None) } else { (s::FONT_GET, Some(Icon::Download)) };
        button(frame, button_area, label, icon, false, action);
        frame.tappable(area, action);
    }
}

/// A row's first two lines.
fn lines<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, width: u32, name: &str, what: &str) {
    let y = area.top_left.y;
    frame.text(&text::BOLD_30, name, Point::new(LEFT, y + 16), width, Align::Left, INK);
    frame.text(&text::REGULAR_26, what, Point::new(LEFT, y + 56), width, Align::Left, INK);
}

fn sample<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, area: Rectangle, family: &str) {
    let Some((_, ink)) = SAMPLES.iter().find(|(name, _)| *name == family) else { return };
    let at = Rectangle::new(Point::new(LEFT, area.top_left.y + 98), SAMPLE);
    let pixels = ink.iter().flat_map(|&two| [two >> 4, two & 15]).map(|ink| Gray4::new(15 - ink));
    frame.paint(|t| t.fill_contiguous(&at, pixels));
}

/// "1.1 MB".
fn megabytes(bytes: u32) -> String {
    let tenths = (bytes / 1024 * 10).div_ceil(1024);
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// Why a font didn't come, on one line.
fn reason(why: Failure) -> &'static str {
    match why {
        Failure::OutOfReach => s::FONT_OUT_OF_REACH,
        Failure::Password | Failure::Refused | Failure::NoAddress => s::FONT_REFUSED,
        Failure::Font(FontError::Connect(ConnectError::Name | ConnectError::Refused)) => s::FONT_NO_SERVER,
        Failure::Font(FontError::Connect(ConnectError::Certificate | ConnectError::Secure)) => s::FONT_NO_TRUST,
        Failure::Font(FontError::Connect(ConnectError::Date | ConnectError::NoClock)) => s::FONT_CLOCK,
        Failure::Font(FontError::Http(_)) => s::FONT_DROPPED,
        // Too many downloads from this address, or trouble of its own.
        Failure::Font(FontError::Status(429 | 500..)) => s::FONT_BUSY,
        Failure::Font(FontError::Status(_)) => s::FONT_MISSING,
        Failure::Font(FontError::Changed) => s::FONT_CHANGED,
        Failure::Font(FontError::Card) => s::FONT_CARD,
        Failure::Radio | Failure::Sync(_) | Failure::Idle | Failure::Guessed => s::FONT_RADIO,
        Failure::TimedOut => s::FONT_TIMED_OUT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::HttpError;

    #[test]
    fn every_offer_has_a_sample() {
        for name in OFFERS.iter().map(|o| o.name).chain([crate::fonts::BUILTIN]) {
            let (_, ink) = SAMPLES.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(ink.len() as u32 * 2, SAMPLE.width * SAMPLE.height, "{name}");
            assert!(ink.contains(&0xFF), "{name}");
        }
    }

    #[test]
    fn a_busy_server_isnt_taken_for_another_file() {
        for (status, text) in [(429, s::FONT_BUSY), (500, s::FONT_BUSY), (503, s::FONT_BUSY), (404, s::FONT_MISSING), (302, s::FONT_MISSING)] {
            assert_eq!(reason(Failure::Font(FontError::Status(status))), text, "{status}");
        }
    }

    #[test]
    fn a_font_without_vietnamese_says_so_in_its_row() {
        let lacking: alloc::vec::Vec<&str> = OFFERS.iter().filter(|o| !o.vietnamese).map(|o| o.name).collect();
        assert_eq!(lacking, ["Atkinson Hyperlegible"]);
        assert!(lacks_vietnamese("Atkinson Hyperlegible") && !lacks_vietnamese("Lora") && !lacks_vietnamese("My own font"));
        // The longest line beside the button, and the longest name.
        let room = (CONTENT_WIDTH - SIDE - 16) as i32;
        assert!(text::REGULAR_26.width(&format!("4 {} · 9.9 MB{}", s::STYLES, s::FONT_NO_VIETNAMESE)) <= room);
        for offer in OFFERS {
            assert!(text::BOLD_30.width(offer.name) <= room, "{}", offer.name);
        }
    }

    #[test]
    fn sizes_and_reasons_fit_their_lines() {
        assert_eq!((megabytes(600_148).as_str(), megabytes(2_995_620).as_str()), ("0.6 MB", "2.9 MB"));
        use ConnectError as C;
        let font = [C::Name, C::Refused, C::Certificate, C::Date, C::Secure, C::NoClock].map(FontError::Connect);
        let font = font.into_iter().chain([FontError::Http(HttpError::Lost), FontError::Status(404), FontError::Status(429), FontError::Changed, FontError::Card]).map(Failure::Font);
        for why in font.chain([Failure::Radio, Failure::OutOfReach, Failure::Password, Failure::Refused, Failure::NoAddress, Failure::TimedOut]) {
            assert!(text::REGULAR_26.width(reason(why)) <= CONTENT_WIDTH as i32, "{}", reason(why));
        }
    }
}
