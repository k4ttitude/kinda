//! Date and time (`13-settings-datetime.html`): the five parts of the clock,
//! each stepped in place, and "Set" and "Update over Wi-Fi", which alone
//! change it.

use embedded_graphics::{pixelcolor::Gray4, prelude::*, primitives::Rectangle};

use super::{foot_note, library::button, strip};
use crate::{
    clock::{DateTime, Field},
    gfx::{
        INK, Icon, IconSize,
        text::{self, Align, Buf},
    },
    nav::{Action, net::Do},
    strings as s,
    view::{CONTENT_WIDTH, Frame, LEFT, MARGIN},
};

/// A row's height, and the side of each of its buttons.
const ROW: u32 = 96;
/// The columns right of the label: -10, -, the value, +, +10.
const VALUE: u32 = 100;
const COLUMNS: u32 = 4 * ROW + VALUE;
/// The Set button: 60 px tall like every button, with the taps of the 96 px
/// around it.
const BUTTON: u32 = 60;

/// `draft` as the user has stepped it, on rows with - and +.
pub fn screen<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, draft: DateTime) {
    strip(frame);
    frame.header(s::DATE_AND_TIME, true);
    // The whole date, so a wrong part shows by its weekday.
    let summary = long_date(draft);
    let font = &text::BOLD_38;
    let area = frame.take(32 + font.line_height() as u32 + 24);
    frame.text(font, summary.as_str(), Point::new(LEFT, area.top_left.y + 32), CONTENT_WIDTH, Align::Center, INK);
    for field in Field::ALL {
        row(frame, draft, field);
    }
    let area = frame.take(32 + ROW);
    let taps = Rectangle::new(Point::new(LEFT, area.top_left.y + 32), Size::new(CONTENT_WIDTH, ROW));
    // The gap above and below the button fits: (96 - 60) / 2.
    let drawn = Rectangle::new(taps.top_left + Point::new(0, (ROW - BUTTON) as i32 / 2), Size::new(CONTENT_WIDTH, BUTTON));
    button(frame, drawn, s::SET, None, true, Action::SetClock);
    frame.tappable(taps, Action::SetClock);
    let update = Action::Net(Do::Time);
    let area = frame.take(ROW);
    button(frame, Rectangle::new(area.top_left + Point::new(MARGIN, (ROW - BUTTON) as i32 / 2), Size::new(CONTENT_WIDTH, BUTTON)), s::CLOCK_UPDATE, None, false, update);
    frame.tappable(area, update);
    foot_note(frame, s::SET_CLOCK_NOTE);
}

/// One part: its label, then - and + around the value, and for the parts
/// with a long range, -10 and +10 outside them.
fn row<D: DrawTarget<Color = Gray4>>(frame: &mut Frame<'_, D>, draft: DateTime, field: Field) {
    let (label, by_ten) = match field {
        Field::Year => (s::YEAR, false),
        Field::Month => (s::MONTH, false),
        Field::Day => (s::DAY, true),
        Field::Hour => (s::HOUR, false),
        Field::Minute => (s::MINUTE, true),
    };
    let area = frame.take(ROW);
    let (y, h) = (area.top_left.y, ROW as i32);
    let font = &text::REGULAR_30;
    let line = |font: &text::Font| y + (h - font.line_height()) / 2;
    frame.text(font, label, Point::new(LEFT, line(font)), CONTENT_WIDTH - COLUMNS, Align::Left, INK);
    let first = LEFT + (CONTENT_WIDTH - COLUMNS) as i32;
    let cell = |x: i32| Rectangle::new(Point::new(x, y), Size::new(ROW, ROW));
    let minus = first + h;
    let value = minus + h;
    let plus = value + VALUE as i32;
    let side = IconSize::M as i32;
    for (x, icon, delta) in [(minus, Icon::Minus, -1), (plus, Icon::Plus, 1)] {
        frame.icon(icon, IconSize::M, Point::new(x + (h - side) / 2, y + (h - side) / 2), INK);
        frame.tappable(cell(x), Action::StepClock(field, delta));
    }
    if by_ten {
        let small = &text::REGULAR_26;
        for (x, label, delta) in [(first, s::MINUS_TEN, -10), (plus + h, s::PLUS_TEN, 10)] {
            frame.text(small, label, Point::new(x, line(small)), ROW, Align::Center, INK);
            frame.tappable(cell(x), Action::StepClock(field, delta));
        }
    }
    let shown = value_text(draft, field);
    frame.text(font, shown.as_str(), Point::new(value, line(font)), VALUE, Align::Center, INK);
}

/// "2026", "Dec", "5", "09".
fn value_text(date: DateTime, field: Field) -> Buf<8> {
    let mut out = Buf::new();
    let value = date.get(field);
    // Short: fits.
    match field {
        Field::Year | Field::Day => out.write_cut(format_args!("{value}")),
        Field::Month => out.write_cut(format_args!("{}", month(date))),
        Field::Hour | Field::Minute => out.write_cut(format_args!("{value:02}")),
    }
    out
}

fn month(date: DateTime) -> &'static str {
    s::MONTHS.get(usize::from(date.get(Field::Month)).saturating_sub(1)).copied().unwrap_or("")
}

/// "Tue 22 Dec 2026, 14:05".
fn long_date(date: DateTime) -> Buf<32> {
    let mut out = Buf::new();
    let weekday = s::WEEKDAYS.get(usize::from(date.weekday())).copied().unwrap_or("");
    // Fits: at most 22 characters.
    out.write_cut(format_args!("{weekday} {} {} {}, ", date.get(Field::Day), month(date), date.get(Field::Year)));
    out.write_cut(format_args!("{}", time_text(date).as_str()));
    out
}

/// "14:05".
pub fn time_text(date: DateTime) -> Buf<8> {
    let mut out = Buf::new();
    out.write_cut(format_args!("{:02}:{:02}", date.get(Field::Hour), date.get(Field::Minute)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::NullTarget;

    fn at(year: u16, month: u8, day: u8, hour: u8, minute: u8) -> DateTime {
        DateTime::new(year, month, day, hour, minute, 0).expect("real")
    }

    #[test]
    fn dates_and_values_read_right() {
        let date = at(2026, 12, 5, 9, 7);
        assert_eq!(long_date(date).as_str(), "Sat 5 Dec 2026, 09:07");
        assert_eq!(Field::ALL.map(|f| alloc::string::String::from(value_text(date, f).as_str())), ["2026", "Dec", "5", "09", "07"]);
        assert!(text::BOLD_38.width("Wed 30 Nov 2088, 08:08") <= CONTENT_WIDTH as i32);
    }

    #[test]
    fn the_screen_fits_and_its_labels_too() {
        let mut target = NullTarget;
        let mut frame = Frame::draw(&mut target);
        screen(&mut frame, DateTime::START);
        assert!(frame.rest().size.height > 0);
        for label in [s::YEAR, s::MONTH, s::DAY, s::HOUR, s::MINUTE] {
            assert!(text::REGULAR_30.width(label) <= (CONTENT_WIDTH - COLUMNS) as i32, "{label}");
        }
    }
}
