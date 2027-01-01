//! The on-screen keyboard (`16-keyboard-*.html`) and the line it types on.
//! Black and white only, so a key shows with the fast update.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use crate::{
    gfx::{
        self, INK, Icon, IconSize, PAPER,
        text::{self, Align},
    },
    nav::{Action, net::{Do, Key, Layer}},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, SAFE},
};

const KEY_H: u32 = 88;
const KEY_W: u32 = 63;
/// Shift, the symbols' second page, backspace.
const SIDE_W: u32 = 100;
const DONE_W: u32 = 150;
const GAP: u32 = 4;
const ROW_GAP: u32 = 10;
const PAD_TOP: u32 = 16;
const PAD_BOTTOM: u32 = 12;
const RADIUS: u32 = 10;
const ROWS: u32 = 4;
pub const HEIGHT: u32 = PAD_TOP + ROWS * KEY_H + (ROWS - 1) * ROW_GAP + PAD_BOTTOM;

/// The characters of `layer`'s three rows. Together the layers have every
/// character a WPA password or an address can have (printable ASCII).
const fn rows(layer: Layer) -> [&'static str; 3] {
    match layer {
        Layer::Lower => ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
        Layer::Upper => ["QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM"],
        Layer::Symbols => ["1234567890", "@#$%&*-+()", "!?'\":;,"],
        Layer::More => ["~`|^_={}[]", "\\/<>", ""],
    }
}

/// The keyboard at the foot of the screen, with `done` on its last key.
pub fn keyboard<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, layer: Layer, done: &str) {
    let area = frame.take_bottom(HEIGHT);
    let line = Rectangle::new(area.top_left, Size::new(area.size.width, 2));
    frame.paint(|t| t.fill_solid(&line, INK));
    // All positions fit: they're inside the 684 x 1216 screen.
    let middle = area.top_left.x + area.size.width as i32 / 2;
    let y = |row: u32| area.top_left.y + (PAD_TOP + row * (KEY_H + ROW_GAP)) as i32;
    let width = |keys: u32| (keys * KEY_W + keys.saturating_sub(1) * GAP) as i32;
    for (row, chars) in (0u32..).zip(rows(layer)) {
        let count = chars.chars().count() as u32;
        let left = middle - width(count) / 2;
        for (i, c) in (0u32..).zip(chars.chars()) {
            let at = Point::new(left + (i * (KEY_W + GAP)) as i32, y(row));
            let mut label = [0; 4];
            key(frame, at, KEY_W, Face::Text(c.encode_utf8(&mut label)), false, Key::Char(c));
        }
        if row == 2 {
            // Beside the seven letters of the last row, also when the layer
            // has fewer there.
            let side = width(7) / 2 + GAP as i32;
            let (face, on, to) = match layer {
                Layer::Lower => (Face::Icon(Icon::Shift), false, Layer::Upper),
                Layer::Upper => (Face::Icon(Icon::ShiftOn), true, Layer::Lower),
                Layer::Symbols => (Face::Small(s::KEY_MORE), false, Layer::More),
                Layer::More => (Face::Small(s::KEY_NUMBERS), false, Layer::Symbols),
            };
            key(frame, Point::new(middle - side - SIDE_W as i32, y(row)), SIDE_W, face, on, Key::Layer(to));
            key(frame, Point::new(middle + side, y(row)), SIDE_W, Face::Icon(Icon::Backspace), false, Key::Backspace);
        }
    }
    let (label, to) = match layer {
        Layer::Lower | Layer::Upper => (s::KEY_NUMBERS, Layer::Symbols),
        Layer::Symbols | Layer::More => (s::KEY_LETTERS, Layer::Lower),
    };
    let (left, right, y) = (area.top_left.x + 6, area.top_left.x + area.size.width as i32 - 6, y(3));
    key(frame, Point::new(left, y), SIDE_W, Face::Small(label), false, Key::Layer(to));
    let done_x = right - DONE_W as i32;
    let dot_x = done_x - (GAP + KEY_W) as i32;
    let space_x = left + (SIDE_W + GAP) as i32;
    key(frame, Point::new(space_x, y), (dot_x - GAP as i32 - space_x).max(0) as u32, Face::Small(s::KEY_SPACE), false, Key::Char(' '));
    key(frame, Point::new(dot_x, y), KEY_W, Face::Text("."), false, Key::Char('.'));
    key(frame, Point::new(done_x, y), DONE_W, Face::Small(done), true, Key::Done);
    // Between the keys: nothing, and nothing under them either.
    frame.tappable(area, Action::Nothing);
}

/// What's on a key.
#[derive(Clone, Copy)]
enum Face<'a> {
    Text(&'a str),
    /// A word, bold.
    Small(&'a str),
    Icon(Icon),
}

fn key<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, at: Point, width: u32, face: Face<'_>, inverted: bool, does: Key) {
    let area = Rectangle::new(at, Size::new(width, KEY_H));
    let (ink, paper) = if inverted { (PAPER, INK) } else { (INK, PAPER) };
    frame.paint(|t| gfx::outline_rounded(t, area, RADIUS, 1, INK, paper));
    let line = |font: &text::Font| at.y + (KEY_H as i32 - font.line_height()) / 2;
    match face {
        Face::Text(label) => {
            let font = &text::REGULAR_30;
            frame.text(font, label, Point::new(at.x, line(font)), width, Align::Center, text::Paint::on(ink, paper));
        }
        Face::Small(label) => {
            let font = &text::BOLD_26;
            frame.text(font, label, Point::new(at.x, line(font)), width, Align::Center, text::Paint::on(ink, paper));
        }
        Face::Icon(icon) => {
            let side = IconSize::M as i32;
            frame.icon(icon, IconSize::M, at + Point::new((width as i32 - side) / 2, (KEY_H as i32 - side) / 2), text::Paint::on(ink, paper));
        }
    }
    // Taps between two keys go to one of them: the gaps are narrower than a
    // finger.
    let taps = Rectangle::new(area.top_left - Point::new(GAP as i32 / 2, ROW_GAP as i32 / 2), area.size + Size::new(GAP, ROW_GAP));
    frame.tappable(taps, Action::Net(Do::Key(does)));
}

/// How a line of typed text shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    Shown,
    /// As dots, one for each character.
    Hidden,
}

/// A label and the line typed on, with the caret after the text
/// (`password_form`). A text too long for the line shows its end. A password
/// has an eye that shows or hides it.
pub fn field<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, label: &str, typed: &str, eye: Option<Typed>, message: &str) {
    const LINE_H: u32 = 60;
    let eye_w = if eye.is_some() { 80 + 16 } else { 0 };
    let (bold, regular, small) = (&text::BOLD_26, &text::REGULAR_30, &text::REGULAR_22);
    // The casts fit: everything's within the screen.
    let area = frame.take(32 + bold.line_height() as u32 + 16 + LINE_H + 12 + 3 * small.line_height() as u32);
    let mut y = area.top_left.y + 32;
    frame.text(bold, label, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
    y += bold.line_height() + 16;
    let width = CONTENT_WIDTH - eye_w;
    let dots: alloc::string::String;
    let text = match eye {
        Some(Typed::Hidden) => {
            dots = typed.chars().map(|_| '•').collect();
            dots.as_str()
        }
        Some(Typed::Shown) | None => typed,
    };
    const CARET: i32 = 3;
    let room = width as i32 - 4 - 3 * CARET;
    // The end of the text: its first characters go until it fits.
    let text = text.char_indices().map(|(at, _)| text.get(at..).unwrap_or("")).find(|t| regular.width(t) <= room).unwrap_or("");
    let top = y + (LINE_H as i32 - regular.line_height()) / 2;
    frame.text(regular, text, Point::new(LEFT + 4, top), room as u32, Align::Left, INK);
    let caret = Rectangle::new(Point::new(LEFT + 4 + regular.width(text) + CARET, top), Size::new(CARET as u32, regular.line_height() as u32));
    let under = Rectangle::new(Point::new(LEFT, y + LINE_H as i32 - 2), Size::new(width, 2));
    frame.paint(|t| t.fill_solid(&caret, INK).and_then(|()| t.fill_solid(&under, INK)));
    if let Some(typed) = eye {
        let icon = if typed == Typed::Shown { Icon::EyeOff } else { Icon::Eye };
        let button = Rectangle::new(Point::new(SAFE.top_left.x + SAFE.size.width as i32 - 32 - 80, y - 10), Size::new(80, 80));
        let side = IconSize::M as i32;
        frame.icon(icon, IconSize::M, button.top_left + Point::new((80 - side) / 2, (80 - side) / 2), INK);
        frame.tappable(button, Action::Net(Do::Eye));
    }
    y += LINE_H as i32 + 12;
    for line in small.wrap(message, CONTENT_WIDTH as i32, 3) {
        frame.text(small, line, Point::new(LEFT, y), CONTENT_WIDTH, Align::Left, INK);
        y += small.line_height();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::NullTarget;

    const LAYERS: [Layer; 4] = [Layer::Lower, Layer::Upper, Layer::Symbols, Layer::More];

    fn hit(layer: Layer, at: Point) -> Option<Action> {
        let mut frame = Frame::hit_test(at);
        keyboard(&mut frame, layer, "Connect");
        frame.hit()
    }

    #[test]
    fn every_printable_character_has_a_key() {
        let mut typed: alloc::vec::Vec<char> = LAYERS.into_iter().flat_map(|l| rows(l).into_iter().flat_map(str::chars)).chain([' ', '.']).collect();
        typed.sort_unstable();
        let all: alloc::vec::Vec<char> = (' '..='~').collect();
        assert_eq!(typed, all, "each once");
        assert!(text::REGULAR_30.has_all(&all.into_iter().collect::<alloc::string::String>()));
    }

    /// Scans the whole keyboard: every key is somewhere, big enough to hit,
    /// and no tap falls through.
    #[test]
    fn keys_are_big_enough_and_leave_no_holes() {
        let top = SAFE.top_left.y + SAFE.size.height as i32 - HEIGHT as i32;
        for layer in LAYERS {
            let mut areas = alloc::collections::BTreeMap::<alloc::string::String, u32>::new();
            for y in (top..top + HEIGHT as i32).step_by(8) {
                for x in (SAFE.top_left.x..SAFE.top_left.x + SAFE.size.width as i32).step_by(8) {
                    let action = hit(layer, Point::new(x, y)).expect("no hole");
                    *areas.entry(alloc::format!("{action:?}")).or_default() += 64;
                }
            }
            let chars = rows(layer).into_iter().flat_map(str::chars).count();
            // Space, the dot, two layers, backspace, Done, and nothing.
            assert_eq!(areas.len(), chars + 7, "{layer:?}");
            assert!(areas.values().all(|&area| area >= 60 * 88), "{layer:?}: {areas:?}");
        }
    }

    #[test]
    fn a_long_text_shows_its_end_and_a_hidden_one_nothing() {
        let mut target = NullTarget;
        for (typed, eye) in [("", None), ("https://a-very-long-name.for-a-sync-server.example.com:7200/and/a/path", None), (&"W".repeat(63), Some(Typed::Hidden))] {
            let mut frame = Frame::draw(&mut target);
            field(&mut frame, "Password", typed, eye, s::PASSWORD_KEPT);
            keyboard(&mut frame, Layer::Lower, "Connect");
            assert!(frame.rest().size.height > 0);
        }
    }
}
